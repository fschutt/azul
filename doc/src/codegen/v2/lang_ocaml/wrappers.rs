//! Idiomatic OCaml wrappers: smart-constructed records with
//! `Gc.finalise` finalisers and a nested `Azul` module hierarchy.
//!
//! For every IR struct that has a matching `<TypeName>_delete` C function
//! (a *wrapped* struct) we emit a record `type app = { mutable raw : az_app
//! Ctypes.structure; mutable disposed : bool }` with `make_app` (arms a
//! `Gc.finalise` that calls `AzApp_delete` once), `dispose_app` and
//! `raw_app` (see `emit_wrapper_record_impl`).
//!
//! On top of that, one nested module per IR class (`Azul.App`, `Azul.Dom`,
//! ...) whose surface is derived from the IR by these type-driven rules —
//! they hold for every class of the given shape, never for a named one:
//!
//! - **Methods** (`emit_method_impl` / `build_method_signature`): an Owned
//!   `String` arg is an OCaml `string`; an Owned arg of a wrapped struct is
//!   that struct's record, passed as `.raw` and marked `disposed` after the
//!   call (the C ABI moved the bytes, so the finaliser must not free them
//!   again — this includes `self` passed by value); a unit enum is its ADT
//!   `<Enum>.t`; a returned wrapped struct comes back as its record.
//! - **`create_raw`**: the IR constructor named `create` (or `new`), 1:1.
//! - **`create`** (`SmartCtor`): ONE smart constructor per class with such a
//!   constructor: `?<x>` per self-consuming `with_<x>` builder (callback
//!   builders per `smart_callback_setter_info`, typed by the callback's
//!   typedef), `?<kind>` for a class matching `layout_callback_factory_info`,
//!   `~<name>` for composite (struct / RefAny) constructor args — a lone
//!   `RefAny` arg is `~data`, the application's `RefAny.t` —
//!   positional scalars, and a trailing `()` when nothing is positional.
//! - **Callbacks** (`host_fn`): every argument whose type is a host-invoker
//!   callback wrapper takes a plain OCaml function (a free function or a
//!   closure); registration with the host invoker happens inside the method.
//!   The function receives the data `RefAny` as a `RefAny.t` it may keep,
//!   every other argument in its OCaml type (`CallbackInfo.t`, borrowed
//!   records, decoded enums) and returns the typedef's OCaml return type.
//! - **`RefAny.key` / `upcast` / `downcast`**: type-safe conversion between an
//!   OCaml value and a `RefAny.t` (a per-type key; no `Obj.magic` for users).
//!   When the class has a `dom()` conversion, `create` returns that `dom`.
//! - **Tag helpers** (`TagHelper`): `create_<tag>()` on a class with
//!   `with_child` becomes `<tag> ~children`; `create_<tag>_with_text(text)`
//!   becomes `<tag> ?css text` (`?css` when the class has `with_css`).
//!
//! Enum modules (`emit_enum_modules_for`) live in their own units, below the
//! per-class modules, so every class module can name `<Enum>.t`.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;

use super::{
    super::{
        config::CodegenConfig,
        generator::CodeBuilder,
        ir::{
            ArgRefKind, CallbackTypedefDef, CodegenIR, ConstantDef, EnumDef, EnumVariantKind,
            FieldRefKind, FunctionArg, FunctionDef, FunctionKind, StructDef, TypeCategory,
        },
        managed_host_invoker::{
            callback_typedef_for, host_invoker_kinds, is_callback_wrapper,
            layout_callback_factory_info, smart_callback_setter_info, wrapper_name,
        },
        managed_lang_helpers::{is_refany_type, vec_list, VecItems},
    },
    alias_is_aggregate,
    functions::ocaml_binding_name,
    inner_pointer_form_type, is_string_type,
    managed::{
        callback_kind_label, invoker_arg, layout_factory_fn_name, register_fn_name, InvokerArg,
    },
    map_type_to_ocaml_typ, ocaml_ffi_type_name, ocaml_module_name, ocaml_wrapper_type_name,
    refany_clone_binding, sanitize_doc, sanitize_identifier, string_delete_binding, to_snake_case,
    types::{is_scalar_payload, is_value_union},
    unit_enum_module,
};

// ============================================================================
// Entry points
// ============================================================================

/// The structs that get a wrapper record: wrappable AND owning native memory
/// (a `_delete` export). Shared by every emitter that must agree on "is this
/// type a record or a raw structure" — records, methods, smart constructors,
/// and the managed prelude.
pub fn record_types<'a>(ir: &'a CodegenIR, config: &CodegenConfig) -> BTreeSet<&'a str> {
    let delete_set = collect_delete_targets(ir);
    ir.structs
        .iter()
        .filter(|s| should_wrap(s, config) && delete_set.contains(s.name.as_str()))
        .map(|s| s.name.as_str())
        .collect()
}

pub fn emit_idiomatic_module_interface_for(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    config: &CodegenConfig,
    belongs: &dyn Fn(&str) -> bool,
) -> Result<()> {
    builder
        .line("(* -------------------------------------------------------------------------- *)");
    builder
        .line("(* Idiomatic per-class submodules (interface).                                *)");
    builder
        .line("(*                                                                            *)");
    builder.line("(* The Dune library name `azul` causes this file to be reachable as the      *)");
    builder.line("(* `Azul` module from the outside; the per-class submodules below appear as  *)");
    builder
        .line("(* `Azul.App`, `Azul.WindowCreateOptions`, etc.                               *)");
    builder
        .line("(* -------------------------------------------------------------------------- *)");
    builder.blank();

    let records = record_types(ir, config);
    for s in ir.structs.iter().filter(|s| belongs(&s.name)) {
        if !should_wrap(s, config) || !class_has_visible_methods(&s.name, ir) {
            continue;
        }
        let plan = ClassPlan::build(s, ir, config, &records);
        plan.emit_interface(builder);
    }

    builder.blank();
    Ok(())
}

pub fn emit_wrapper_records_for(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    config: &CodegenConfig,
    belongs: &dyn Fn(&str) -> bool,
) -> Result<()> {
    builder
        .line("(* -------------------------------------------------------------------------- *)");
    builder
        .line("(* Wrapper records + Gc.finalise finalisers.                                  *)");
    builder
        .line("(* -------------------------------------------------------------------------- *)");
    builder.blank();

    let records = record_types(ir, config);
    for s in ir.structs.iter().filter(|s| belongs(&s.name)) {
        if !records.contains(s.name.as_str()) {
            continue;
        }
        emit_wrapper_record_impl(builder, s);
    }
    Ok(())
}

pub fn emit_idiomatic_module_implementation_for(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    config: &CodegenConfig,
    belongs: &dyn Fn(&str) -> bool,
) -> Result<()> {
    builder
        .line("(* -------------------------------------------------------------------------- *)");
    builder
        .line("(* Idiomatic per-class submodules (implementation).                           *)");
    builder
        .line("(* -------------------------------------------------------------------------- *)");
    builder.blank();

    // Polymorphic-variant views — must be defined identically to the
    // .mli so the interface matches the implementation. Without these
    // `dune build` fails with
    //   The type az_foo_view is required but not provided.
    emit_union_variant_interface(builder, ir, config, belongs);

    let records = record_types(ir, config);
    for s in ir.structs.iter().filter(|s| belongs(&s.name)) {
        if !should_wrap(s, config) || !class_has_visible_methods(&s.name, ir) {
            continue;
        }
        let plan = ClassPlan::build(s, ir, config, &records);
        plan.emit_implementation(builder);
    }

    builder.blank();
    Ok(())
}

/// `azul_enums_<module>.ml`: one module per enum of the api.json module —
/// the ADT of every unit enum (`type t = | DoNothing | RefreshDom`,
/// `to_int` / `of_int`) and the derive capabilities of every enum, all
/// typed on `t`. No `.mli`: the whole surface is the interface.
pub fn emit_enum_modules_for(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    config: &CodegenConfig,
    belongs: &dyn Fn(&str) -> bool,
) -> Result<()> {
    let records = record_types(ir, config);
    for e in ir.enums.iter().filter(|e| belongs(&e.name)) {
        if !config.should_include_type(&e.name) || !e.generic_params.is_empty() {
            continue;
        }
        if !e.is_union {
            // Same predicate as `map_type_to_ocaml_typ`'s `<Enum>.t`, so a
            // signature never names a module this layer did not emit.
            if unit_enum_module(&e.name, ir).is_some() {
                emit_unit_enum_module(builder, e, ir);
            }
            continue;
        }
        if matches!(
            e.category,
            TypeCategory::Recursive
                | TypeCategory::GenericTemplate
                | TypeCategory::DestructorOrClone
        ) {
            continue;
        }
        emit_union_enum_module(builder, e, ir, &records);
    }
    // Monomorphized generic aliases (`CaretColorValue =
    // CssPropertyValue<CaretColor>`) are real tagged unions in azul.h with
    // their own entry points, but they live in `ir.type_aliases`, so
    // `find_enum` never sees them and 119 of them had no surface at all -
    // no equality, no debug string, no variant constructor, no free.
    for ta in ir.type_aliases.iter().filter(|ta| belongs(&ta.name)) {
        if !config.should_include_type(&ta.name) {
            continue;
        }
        // Only the aggregates: a scalar alias (`GLuint = u32`) has no
        // entry points of its own and no `Ctypes.structure` view.
        if !alias_is_aggregate(ir, &ta.name) {
            continue;
        }
        emit_value_module(builder, ir, &ta.name, &records);
    }
    Ok(())
}

// ============================================================================
// Filters
// ============================================================================

fn should_wrap(s: &StructDef, config: &CodegenConfig) -> bool {
    if !config.should_include_type(&s.name) {
        return false;
    }
    if !s.generic_params.is_empty() {
        return false;
    }
    !matches!(
        s.category,
        TypeCategory::Recursive
            | TypeCategory::VecRef
            | TypeCategory::DestructorOrClone
            | TypeCategory::GenericTemplate
    )
}

fn collect_delete_targets(ir: &CodegenIR) -> BTreeSet<&str> {
    ir.functions
        .iter()
        .filter(|f| f.kind == FunctionKind::Delete)
        .map(|f| f.class_name.as_str())
        .collect()
}

fn class_has_visible_methods(class_name: &str, ir: &CodegenIR) -> bool {
    // Trait-only classes ARE admitted. When first tried the module could
    // carry only `equal` / `hash` / `to_string`, so every other derive a
    // class declared flipped from "absent" to "missing" and the gap grew
    // 272 -> 1321. The module now carries the whole list - equal, hash,
    // to_string, compare, partial_compare, clone, default - so a class with
    // nothing but trait exports is strictly better off with one.
    ir.functions_for_class(class_name).next().is_some()
}

// ============================================================================
// Wrapper records (.ml)
// ============================================================================

fn emit_wrapper_record_impl(builder: &mut CodeBuilder, s: &StructDef) {
    let wrapper = ocaml_wrapper_type_name(&s.name);
    let ffi = ocaml_ffi_type_name(&s.name);
    // The C `_delete` symbol is `Az<TypeName>_delete`. The name is built
    // by `ocaml_binding_name`, never spelled here, so the finaliser cannot
    // be left naming a value the FFI layer no longer defines.
    let delete_binding = ocaml_binding_name(&format!("Az{}_delete", s.name));

    if !s.doc.is_empty() {
        for d in &s.doc {
            builder.line(&format!("(* {} *)", sanitize_doc(d)));
        }
    }
    builder.line(&format!(
        "type {} = {{ mutable raw : {} Ctypes.structure; mutable disposed : bool }}",
        wrapper, ffi
    ));
    builder.line(&format!(
        "let make_{} (raw : {} Ctypes.structure) : {} =",
        wrapper, ffi, wrapper
    ));
    builder.indent();
    builder.line("let r = { raw; disposed = false } in");
    builder.line("Gc.finalise");
    builder.line("  (fun a ->");
    builder.line("     if not a.disposed then begin");
    // _delete usually expects a pointer to the FFI struct.
    builder.line(&format!(
        "       (try {} (Ctypes.addr a.raw) with _ -> ());",
        delete_binding
    ));
    builder.line("       a.disposed <- true");
    builder.line("     end)");
    builder.line("  r;");
    builder.line("r");
    builder.dedent();
    builder.blank();

    builder.line(&format!(
        "let dispose_{} (a : {}) : unit =",
        wrapper, wrapper
    ));
    builder.indent();
    builder.line("if not a.disposed then begin");
    builder.indent();
    builder.line(&format!(
        "(try {} (Ctypes.addr a.raw) with _ -> ());",
        delete_binding
    ));
    builder.line("a.disposed <- true");
    builder.dedent();
    builder.line("end");
    builder.dedent();
    builder.blank();

    builder.line(&format!(
        "let raw_{} (a : {}) : {} Ctypes.structure = a.raw",
        wrapper, wrapper, ffi
    ));
    builder.blank();
}

// ============================================================================
// Class plan: what the .mli and the .ml must agree on
// ============================================================================

/// How one user argument crosses the wrapper boundary. Type-driven.
enum ArgPass {
    /// Owned IR `String`: accept `string`, pass `(azul_az_string x)`.
    String,
    /// Unit enum: accept `<Enum>.t`, pass `(<Enum>.to_int x)`.
    UnitEnum(String),
    /// Owned wrapped struct: accept its record, pass `x.raw`, mark it
    /// `disposed` after the call (the C ABI moved the bytes).
    Record(String),
    /// Owned `RefAny`: accept `ref_any`, pass a CLONE (the engine takes its
    /// own reference), so the caller's value stays usable - the same `data`
    /// can go to several widgets. Carries the clone's `foreign` value, which
    /// `refany_clone_binding` reads off the IR.
    RefAny(String),
    /// Owned host-invoker callback wrapper: accept the OCaml function
    /// (`host_fn`), register it with the host invoker and pass the result.
    HostFn {
        register: String,
        adapter: String,
        /// `azul_register_<kind>` returns a record (consume it) or raw bytes.
        returns_record: bool,
    },
    /// Everything else: the Ctypes value as-is.
    Raw,
    /// An owned Option: accept an OCaml `option`, pass the FFI option.
    Opt(OcOpt),
}

struct ArgPlan {
    /// OCaml identifier (snake, keyword-safe).
    id: String,
    /// Type in the `val` signature.
    sig: String,
    pass: ArgPass,
    /// Scalar args stay positional in smart constructors; composites are
    /// labelled.
    scalar: bool,
}

fn is_primitive(t: &str) -> bool {
    matches!(
        t,
        "bool"
            | "u8"
            | "c_uchar"
            | "i8"
            | "c_char"
            | "char"
            | "u16"
            | "i16"
            | "u32"
            | "c_uint"
            | "i32"
            | "c_int"
            | "u64"
            | "i64"
            | "f32"
            | "f64"
            | "usize"
            | "isize"
    )
}

/// An Option mirror at the OCaml surface: `'a option` both ways. `inner`
/// is how the payload crosses; `none` / `some` / `delete` are the FFI
/// bindings, `into_some` the generated payload view (struct, C enum, scalar
/// and wrapped Boxed payloads: without it a return keeps the raw option).
#[derive(Clone)]
pub(super) struct OcOpt {
    none: String,
    some: String,
    pub(super) delete: Option<String>,
    into_some: Option<String>,
    inner: OcInner,
}

#[derive(Clone)]
pub(super) enum OcInner {
    /// `string`: `azul_az_string` in, `azul_string_of_az` out.
    Str,
    /// A wrapper record: moved in (`.raw`, marked disposed), cloned out
    /// into a fresh record.
    Record { name: String, clone: Option<String> },
    /// A C enum: its OCaml module (`DarkLightMode`), crossing as the `int`
    /// discriminant (`to_int` in, `of_int` out).
    Enum(String),
    /// The FFI value itself (`int`, a raw struct).
    Raw(String),
    /// A tagged-union payload (`XmlError`): its `Ctypes.structure` of type
    /// `ty`, deep copied out with `clone` before the Result holding it is
    /// deleted (the payload view aliases the Result's own bytes).
    Union { ty: String, clone: String },
}

impl OcOpt {
    pub(super) fn user_type(&self) -> String {
        oc_inner_type(&self.inner)
    }

    /// The FFI option for the OCaml option `id`.
    pub(super) fn to_ffi(&self, id: &str) -> String {
        let some = match &self.inner {
            OcInner::Str => "(azul_az_string __v)".to_string(),
            OcInner::Record { .. } => "(__v.disposed <- true; __v.raw)".to_string(),
            OcInner::Enum(m) => format!("({}.to_int __v)", m),
            OcInner::Raw(_) | OcInner::Union { .. } => "__v".to_string(),
        };
        format!(
            "(match {} with None -> {} () | Some __v -> {} {})",
            id, self.none, self.some, some
        )
    }

    /// The OCaml option for the FFI option `expr`, which is released (its
    /// payload copied out first); `None` when the payload cannot be read.
    pub(super) fn of_ffi(&self, expr: &str) -> Option<String> {
        let into = self.into_some.as_ref()?;
        let take = oc_take(&self.inner)?;
        let release = self
            .delete
            .as_ref()
            .map(|d| format!(" {} (Ctypes.addr __o);", d))
            .unwrap_or_default();
        Some(format!(
            "(let __o = {} in let __v = Option.map {} ({} __o) in{} __v)",
            expr, take, into, release
        ))
    }
}

/// A Result mirror at the OCaml surface: `('ok, 'err) result`. Each side is
/// taken apart like an Option payload; a unit Ok is `()`.
#[derive(Clone)]
struct OcRes {
    ffi: String,
    ok: Option<OcInner>,
    err: OcInner,
    delete: Option<String>,
}

/// The function that takes a payload view over: the text, a fresh record
/// (a deep copy), or the value itself. `None` when the payload has no deep
/// copy to take.
fn oc_take(inner: &OcInner) -> Option<String> {
    Some(match inner {
        OcInner::Str => "azul_string_of_az".to_string(),
        OcInner::Record { name, clone: Some(c) } => {
            format!("(fun __p -> make_{} ({} (Ctypes.addr __p)))", name, c)
        }
        OcInner::Record { clone: None, .. } => return None,
        OcInner::Enum(m) => format!("(fun __p -> Option.get ({}.of_int __p))", m),
        OcInner::Raw(_) => "(fun __p -> __p)".to_string(),
        OcInner::Union { clone, .. } => format!("(fun __p -> {} (Ctypes.addr __p))", clone),
    })
}

fn oc_inner_type(inner: &OcInner) -> String {
    match inner {
        OcInner::Str => "string".to_string(),
        OcInner::Record { name, .. } => name.clone(),
        OcInner::Enum(m) => format!("{}.t", m),
        OcInner::Raw(t) => t.clone(),
        OcInner::Union { ty, .. } => ty.clone(),
    }
}

impl OcRes {
    fn user_type(&self) -> String {
        format!(
            "({}, {}) result",
            self.ok.as_ref().map(oc_inner_type).unwrap_or_else(|| "unit".to_string()),
            oc_inner_type(&self.err)
        )
    }

    fn of_ffi(&self, expr: &str) -> Option<String> {
        let ok = match &self.ok {
            Some(o) => format!(
                "Ok ({} (Option.get ({}_intoOk __r)))",
                oc_take(o)?,
                self.ffi
            ),
            None => "Ok ()".to_string(),
        };
        let err = format!(
            "Error ({} (Option.get ({}_intoErr __r)))",
            oc_take(&self.err)?,
            self.ffi
        );
        let release = self
            .delete
            .as_ref()
            .map(|d| format!(" {} (Ctypes.addr __r);", d))
            .unwrap_or_default();
        Some(format!(
            "(let __r = {} in let __v = if {}_is_ok __r then {} else {} in{} __v)",
            expr, self.ffi, ok, err, release
        ))
    }
}

/// The payload shape of `payload` for a Result side; only struct and
/// tagged-union payloads have the generated `intoOk` / `intoErr` view (a
/// union also needs a deep copy, to outlive the Result it is read from).
fn oc_payload(payload: &str, ir: &CodegenIR, records: &BTreeSet<&str>) -> Option<OcInner> {
    if is_value_union(ir, payload) {
        let clone = ir
            .functions
            .iter()
            .find(|f| f.class_name == payload && f.kind == FunctionKind::DeepCopy)
            .map(|f| ocaml_binding_name(&f.c_name))?;
        return Some(OcInner::Union {
            ty: map_type_to_ocaml_typ(payload, ir),
            clone,
        });
    }
    let s = ir.find_struct(payload)?;
    if matches!(
        s.category,
        TypeCategory::VecRef
            | TypeCategory::Boxed
            | TypeCategory::Recursive
            | TypeCategory::DestructorOrClone
            | TypeCategory::GenericTemplate
    ) {
        return None;
    }
    Some(if is_string_type(ir, payload) {
        OcInner::Str
    } else if records.contains(payload) {
        OcInner::Record {
            name: ocaml_wrapper_type_name(payload),
            clone: ir.functions_for_class(payload)
                .find(|f| f.kind == FunctionKind::DeepCopy)
                .map(|f| ocaml_binding_name(&f.c_name)),
        }
    } else {
        OcInner::Raw(map_type_to_ocaml_typ(payload, ir))
    })
}

fn oc_result(t: &str, ir: &CodegenIR, records: &BTreeSet<&str>) -> Option<OcRes> {
    let t = t.trim();
    // The `intoOk` / `intoErr` views exist for these names (types.rs).
    if !t.starts_with("Result") {
        return None;
    }
    let (ok, err) = ir.result_payloads(t)?;
    let ok = match ok {
        Some(o) => Some(oc_payload(o, ir, records)?),
        None => None,
    };
    let res = OcRes {
        ffi: ocaml_ffi_type_name(t),
        ok,
        err: oc_payload(err?, ir, records)?,
        delete: ir.functions_for_class(t)
            .find(|f| f.kind == FunctionKind::Delete)
            .map(|f| ocaml_binding_name(&f.c_name)),
    };
    res.of_ffi("x")?;
    Some(res)
}

pub(super) fn oc_option(t: &str, ir: &CodegenIR, records: &BTreeSet<&str>) -> Option<OcOpt> {
    let t = t.trim();
    let payload = ir.option_payload(t)?;
    if is_refany_type(payload, ir) || is_callback_wrapper(ir, payload) {
        return None;
    }
    let none = ir.variant_constructor(t, "None")?;
    let some = ir.variant_constructor(t, "Some")?;
    let binding = |kind: FunctionKind, class: &str| {
        ir.functions_for_class(class)
            .find(|f| f.kind == kind)
            .map(|f| ocaml_binding_name(&f.c_name))
    };
    let c_enum = ir.find_enum(payload).is_some_and(|p| !p.is_union);
    let inner = if is_string_type(ir, payload) {
        OcInner::Str
    } else if records.contains(payload) {
        OcInner::Record {
            name: ocaml_wrapper_type_name(payload),
            clone: binding(FunctionKind::DeepCopy, payload),
        }
    } else if c_enum {
        let t = map_type_to_ocaml_typ(payload, ir);
        OcInner::Enum(t.trim_end_matches(".t").to_string())
    } else {
        OcInner::Raw(map_type_to_ocaml_typ(payload, ir))
    };
    // The payload view types.rs generates for struct, C enum and scalar
    // payloads. A Boxed struct is read only when it has a wrapper record,
    // which deep copies it out before the Option is released.
    let into_some = (c_enum
        || is_scalar_payload(payload)
        || ir.find_struct(payload).is_some_and(|s| match s.category {
            TypeCategory::VecRef
            | TypeCategory::Recursive
            | TypeCategory::DestructorOrClone
            | TypeCategory::GenericTemplate => false,
            TypeCategory::Boxed => records.contains(payload),
            _ => true,
        }))
    .then(|| format!("{}_intoSome", ocaml_ffi_type_name(t)));
    Some(OcOpt {
        none: ocaml_binding_name(&none.c_name),
        some: ocaml_binding_name(&some.c_name),
        delete: binding(FunctionKind::Delete, t),
        into_some,
        inner,
    })
}

impl ArgPlan {
    fn build(a: &FunctionArg, ir: &CodegenIR, records: &BTreeSet<&str>) -> ArgPlan {
        let id = sanitize_identifier(&to_snake_case(&a.name));
        let t = a.type_name.trim();
        let (sig, pass, scalar) = match a.ref_kind {
            ArgRefKind::Owned if oc_option(t, ir, records).is_some() => {
                let o = oc_option(t, ir, records).unwrap();
                (format!("{} option", o.user_type()), ArgPass::Opt(o), false)
            }
            ArgRefKind::Owned => {
                let host_kind = if is_callback_wrapper(ir, t) {
                    host_invoker_kinds(ir).find(|cb| wrapper_name(cb) == t)
                } else {
                    None
                };
                if is_string_type(ir, t) {
                    ("string".to_string(), ArgPass::String, true)
                } else if is_refany_type(t, ir) {
                    (
                        "ref_any".to_string(),
                        ArgPass::RefAny(refany_clone_binding(ir).unwrap_or_default()),
                        false,
                    )
                } else if let Some(cb) = host_kind {
                    let (fn_sig, adapter) = host_fn(cb, ir, records);
                    (
                        format!("({})", fn_sig),
                        ArgPass::HostFn {
                            register: register_fn_name(t),
                            adapter,
                            returns_record: records.contains(t),
                        },
                        false,
                    )
                } else if records.contains(t) {
                    let r = ocaml_wrapper_type_name(t);
                    (r.clone(), ArgPass::Record(r), false)
                } else if let Some(m) = unit_enum_module(t, ir) {
                    (format!("{}.t", m), ArgPass::UnitEnum(m), true)
                } else {
                    (map_type_to_ocaml_typ(t, ir), ArgPass::Raw, is_primitive(t))
                }
            }
            ArgRefKind::Ref | ArgRefKind::RefMut | ArgRefKind::Ptr | ArgRefKind::PtrMut => {
                (inner_pointer_form_type(t, ir), ArgPass::Raw, false)
            }
        };
        ArgPlan {
            id,
            sig,
            pass,
            scalar,
        }
    }

    /// The parameter as written after `let f`.
    fn param(&self) -> String {
        match &self.pass {
            ArgPass::Record(r) => format!("({} : {})", self.id, r),
            ArgPass::RefAny(_) => format!("({} : ref_any)", self.id),
            ArgPass::Opt(o) => format!("({} : {} option)", self.id, o.user_type()),
            _ => self.id.clone(),
        }
    }

    /// The expression handed to the `foreign` binding.
    fn call_expr(&self) -> String {
        match &self.pass {
            ArgPass::String => format!("(azul_az_string {})", self.id),
            ArgPass::UnitEnum(m) => format!("({}.to_int {})", m, self.id),
            ArgPass::Record(_) => format!("{}.raw", self.id),
            ArgPass::RefAny(clone) => format!("({} (Ctypes.addr {}.raw))", clone, self.id),
            ArgPass::HostFn {
                register,
                adapter,
                returns_record,
            } => {
                let reg = format!("(let __f = {} in {} {})", self.id, register, adapter);
                if *returns_record {
                    format!("(let __cb = {} in __cb.disposed <- true; __cb.raw)", reg)
                } else {
                    reg
                }
            }
            ArgPass::Raw => self.id.clone(),
            ArgPass::Opt(o) => o.to_ffi(&self.id),
        }
    }

    fn consumes(&self) -> bool {
        matches!(self.pass, ArgPass::Record(_))
    }
}

/// How a return value comes back. Type-driven.
enum RetPlan {
    Unit,
    /// A wrapped struct: `make_<record>` arms the finaliser.
    Record(String),
    /// A unit enum: decoded to `<Enum>.t`.
    UnitEnum(String),
    /// Anything else: the Ctypes value as-is.
    Raw(String),
    /// An Option whose payload can be read: an OCaml `option`.
    Opt(OcOpt),
    /// A Result whose sides can be read: an OCaml `result`.
    Res(OcRes),
}

impl RetPlan {
    fn build(return_type: Option<&str>, ir: &CodegenIR, records: &BTreeSet<&str>) -> RetPlan {
        let t = return_type.map(str::trim).unwrap_or("");
        if matches!(t, "" | "void" | "()" | "c_void") {
            return RetPlan::Unit;
        }
        if records.contains(t) {
            return RetPlan::Record(ocaml_wrapper_type_name(t));
        }
        if let Some(o) = oc_option(t, ir, records).filter(|o| o.of_ffi("x").is_some()) {
            return RetPlan::Opt(o);
        }
        if let Some(r) = oc_result(t, ir, records) {
            return RetPlan::Res(r);
        }
        if let Some(m) = unit_enum_module(t, ir) {
            return RetPlan::UnitEnum(m);
        }
        RetPlan::Raw(map_type_to_ocaml_typ(t, ir))
    }

    fn sig(&self) -> String {
        match self {
            RetPlan::Unit => "unit".to_string(),
            RetPlan::Record(r) => r.clone(),
            RetPlan::UnitEnum(m) => format!("{}.t", m),
            RetPlan::Raw(t) => t.clone(),
            RetPlan::Opt(o) => format!("{} option", o.user_type()),
            RetPlan::Res(r) => r.user_type(),
        }
    }

    /// Wrap the raw call expression into the surfaced value.
    fn wrap(&self, call: &str) -> String {
        match self {
            RetPlan::Unit | RetPlan::Raw(_) => call.to_string(),
            RetPlan::Record(r) => format!("make_{} ({})", r, call),
            RetPlan::UnitEnum(m) => format!(
                "(match {}.of_int ({}) with | Some x -> x | None -> failwith \"invalid {} \
                 discriminant\")",
                m, call, m
            ),
            RetPlan::Opt(o) => o.of_ffi(call).unwrap_or_else(|| call.to_string()),
            RetPlan::Res(r) => r.of_ffi(call).unwrap_or_else(|| call.to_string()),
        }
    }

    /// The inverse, for values a host closure hands back to libazul: a
    /// record is moved out (`.raw`) and consumed; everything else is the
    /// raw value already.
    fn to_raw(&self, expr: &str) -> String {
        match self {
            RetPlan::Record(r) => format!(
                "(let (__d : {}) = {} in let __r = __d.raw in __d.disposed <- true; __r)",
                r, expr
            ),
            _ => expr.to_string(),
        }
    }
}

/// One wrapper method, planned once for both files.
struct MethodPlan<'a> {
    func: &'a FunctionDef,
    name: String,
    takes_self: bool,
    self_by_value: bool,
    args: Vec<ArgPlan>,
    ret: RetPlan,
    /// `t` when the method returns its own class, else `ret.sig()`.
    ret_sig: String,
}

impl<'a> MethodPlan<'a> {
    fn build(
        func: &'a FunctionDef,
        class_name: &str,
        ir: &CodegenIR,
        records: &BTreeSet<&str>,
    ) -> MethodPlan<'a> {
        let takes_self = matches!(
            func.kind,
            FunctionKind::Method | FunctionKind::MethodMut | FunctionKind::DeepCopy
        );
        // For instance methods the first IR arg IS the implicit self — skip
        // it regardless of how api.json named it.
        let user_args: Vec<&FunctionArg> = func
            .args
            .iter()
            .skip(if takes_self && !func.args.is_empty() { 1 } else { 0 })
            .filter(|a| !func.is_receiver_arg(a))
            .collect();
        let self_by_value = takes_self
            && func
                .args
                .first()
                .map(|a| matches!(a.ref_kind, ArgRefKind::Owned))
                .unwrap_or(false);
        let ret = RetPlan::build(func.return_type.as_deref(), ir, records);
        let returns_self = func
            .return_type
            .as_deref()
            .map(|r| r.trim() == class_name)
            .unwrap_or(false);
        MethodPlan {
            func,
            name: method_emission_name(func, ir),
            takes_self,
            self_by_value,
            args: user_args
                .into_iter()
                .map(|a| ArgPlan::build(a, ir, records))
                .collect(),
            ret_sig: if returns_self {
                "t".to_string()
            } else {
                ret.sig()
            },
            ret,
        }
    }

    fn signature(&self) -> String {
        let mut atoms: Vec<String> = Vec::new();
        if self.takes_self {
            atoms.push("t".to_string());
        }
        atoms.extend(self.args.iter().map(|a| a.sig.clone()));
        if atoms.is_empty() {
            atoms.push("unit".to_string());
        }
        format!("val {} : {} -> {}", self.name, atoms.join(" -> "), self.ret_sig)
    }

    fn implementation(&self, has_wrapper: bool) -> String {
        let mut params: Vec<String> = Vec::new();
        let mut call_args: Vec<String> = Vec::new();
        let mut consumed: Vec<String> = Vec::new();
        if self.takes_self {
            // Type-annotate `self` so OCaml resolves the `.raw` / `.disposed`
            // field access to THIS wrapper's record (all wrappers share the
            // field labels).
            params.push("(self : t)".to_string());
            call_args.push(match (has_wrapper, self.self_by_value) {
                (true, true) => "self.raw".to_string(),
                (true, false) => "(Ctypes.addr self.raw)".to_string(),
                (false, true) => "self".to_string(),
                (false, false) => "(Ctypes.addr self)".to_string(),
            });
            if has_wrapper && self.self_by_value {
                consumed.push("self".to_string());
            }
        }
        for a in &self.args {
            params.push(a.param());
            call_args.push(a.call_expr());
            if a.consumes() {
                consumed.push(a.id.clone());
            }
        }
        let param_str = if params.is_empty() {
            "()".to_string()
        } else {
            params.join(" ")
        };
        let raw_binding = ocaml_binding_name(&self.func.c_name);
        let call = if call_args.is_empty() {
            format!("{} ()", raw_binding)
        } else {
            format!("{} {}", raw_binding, call_args.join(" "))
        };
        let value = self.ret.wrap(&call);
        // Consume AFTER the call: the C ABI took the bytes by value, so the
        // record's `Gc.finalise` must not re-fire `Az<X>_delete` on them.
        let consume_str: String = consumed
            .iter()
            .map(|c| format!("{}.disposed <- true", c))
            .collect::<Vec<_>>()
            .join("; ");
        let body = if consumed.is_empty() {
            value
        } else if matches!(self.ret, RetPlan::Unit) {
            format!("{}; {}", value, consume_str)
        } else {
            format!("let __ret = {} in {}; __ret", value, consume_str)
        };
        format!("let {} {} = {}", self.name, param_str, body)
    }
}

// ----------------------------------------------------------------------------
// Smart constructor
// ----------------------------------------------------------------------------

/// What `create` builds on.
enum BaseCtor {
    /// The IR constructor, reachable as `create_raw`.
    Raw { name: String },
    /// A class matching `layout_callback_factory_info`: `_default()` plus
    /// the host-invoker splice, through `azul_<class>_with_layout`.
    Layout {
        label: String,
        closure_sig: String,
        adapter: String,
        factory: String,
        default_ctor: String,
    },
}

/// One of the base constructor's own arguments.
enum CtorArg {
    Positional(ArgPlan),
    Labelled(ArgPlan),
    /// The lone `RefAny` of the constructor: `~data`, the caller's
    /// `RefAny.t` (cloned into the call).
    Model { label: String },
}

enum OptionKind {
    /// `?label:<sig>` -> `<method> __obj v`.
    Value { method: String, sig: String },
    /// `?label:(data, fn)` -> `<method> __obj data fn`: the method's
    /// callback argument already takes the OCaml function (`host_fn`).
    Callback { method: String, fn_sig: String },
}

struct CtorOption {
    label: String,
    kind: OptionKind,
}

struct SmartCtor {
    base: BaseCtor,
    options: Vec<CtorOption>,
    args: Vec<CtorArg>,
    /// `(<dom method>, its return)` when the class converts to a DOM.
    finish: Option<(String, RetPlan)>,
    ret_sig: String,
}

fn is_ctor_kind(kind: FunctionKind) -> bool {
    matches!(kind, FunctionKind::Constructor | FunctionKind::StaticMethod)
}

/// The IR constructor `create` surfaces (as `create_raw`): the one named
/// `create`, else the one named `new`. Must return the class.
fn base_constructor<'a>(class_name: &'a str, ir: &'a CodegenIR) -> Option<&'a FunctionDef> {
    let returns_class = |f: &FunctionDef| {
        f.return_type
            .as_deref()
            .map(|r| r.trim() == class_name)
            .unwrap_or(false)
    };
    let has_literal_create = ir
        .functions_for_class(class_name)
        .any(|f| is_ctor_kind(f.kind) && f.method_name == "create" && returns_class(f));
    ir.functions_for_class(class_name).find(|f| {
        is_ctor_kind(f.kind)
            && returns_class(f)
            && (f.method_name == "create" || (f.method_name == "new" && !has_literal_create))
    })
}

fn is_base_constructor(func: &FunctionDef, ir: &CodegenIR) -> bool {
    base_constructor(&func.class_name, ir)
        .map(|b| std::ptr::eq(b, func))
        .unwrap_or(false)
}

/// A host-invoker callback kind as the OCaml user writes it, and the
/// trampoline (`adapter`, a function of `__f`, the user's function) that turns
/// it into the low-level closure `azul_register_<kind>` / the layout factory
/// call. Every argument arrives in its OCaml type: the data `RefAny` as the
/// `ref_any` clone the invoker made (keepable), structs as their OCaml value
/// (`CallbackInfo.t` is the structure itself), records borrowed (`disposed`
/// set, so no finaliser ever deletes engine memory), unit enums decoded. The
/// return is the typedef's OCaml type, converted back by `RetPlan::to_raw`.
fn host_fn(cb: &CallbackTypedefDef, ir: &CodegenIR, records: &BTreeSet<&str>) -> (String, String) {
    let ret = RetPlan::build(cb.return_type.as_deref(), ir, records);
    let mut params: Vec<String> = Vec::new();
    let mut user_args: Vec<String> = Vec::new();
    let mut sig: Vec<String> = Vec::new();
    for (i, a) in cb.args.iter().enumerate() {
        let v = format!("__a{}", i);
        params.push(v.clone());
        match invoker_arg(a, ir) {
            InvokerArg::Model => {
                user_args.push(v);
                sig.push("ref_any".to_string());
            }
            InvokerArg::TypedPtr { typ_value, .. } => {
                let t = a.type_name.trim();
                if records.contains(t) {
                    let r = ocaml_wrapper_type_name(t);
                    user_args.push(format!(
                        "({{ raw = Ctypes.(!@) {}; disposed = true }} : {})",
                        v, r
                    ));
                    sig.push(r);
                } else {
                    user_args.push(format!("(Ctypes.(!@) {})", v));
                    sig.push(format!("{} Ctypes.structure", typ_value));
                }
            }
            InvokerArg::UnitEnum { module, .. } => {
                user_args.push(v);
                sig.push(format!("{}.t", module));
            }
            InvokerArg::Opaque => {
                user_args.push(v);
                sig.push("unit Ctypes.ptr".to_string());
            }
        }
    }
    if params.is_empty() {
        params.push("()".to_string());
        user_args.push("()".to_string());
        sig.push("unit".to_string());
    }
    sig.push(ret.sig());
    let call = ret.to_raw(&format!("__f {}", user_args.join(" ")));
    (
        sig.join(" -> "),
        format!("(fun {} -> {})", params.join(" "), call),
    )
}

/// A self-consuming `with_<x>` builder returning the class becomes the
/// optional `?<x>` of `create`.
fn builder_option(
    f: &FunctionDef,
    s: &StructDef,
    ir: &CodegenIR,
    records: &BTreeSet<&str>,
) -> Option<CtorOption> {
    if !matches!(
        f.kind,
        FunctionKind::Method | FunctionKind::MethodMut | FunctionKind::DeepCopy
    ) {
        return None;
    }
    if f.return_type.as_deref().map(str::trim) != Some(s.name.as_str()) {
        return None;
    }
    let raw_label = f.method_name.strip_prefix("with_")?;
    let label = sanitize_identifier(&to_snake_case(raw_label));
    let method = method_emission_name(f, ir);
    if let Some((_, wrapper)) = smart_callback_setter_info(f) {
        let cb_arg = f.args.iter().find(|a| a.type_name.trim() == wrapper)?;
        let plan = ArgPlan::build(cb_arg, ir, records);
        if !matches!(plan.pass, ArgPass::HostFn { .. }) {
            return None;
        }
        return Some(CtorOption {
            label,
            kind: OptionKind::Callback {
                method,
                fn_sig: plan.sig,
            },
        });
    }
    if f.args.len() != 2 || !f.is_receiver_arg(&f.args[0]) {
        return None;
    }
    let arg = ArgPlan::build(&f.args[1], ir, records);
    Some(CtorOption {
        label,
        kind: OptionKind::Value {
            method,
            sig: arg.sig,
        },
    })
}

/// The `dom(self) -> <wrapped struct>` conversion of a widget class.
fn dom_conversion(s: &StructDef, ir: &CodegenIR, records: &BTreeSet<&str>) -> Option<(String, RetPlan)> {
    let f = ir.functions_for_class(&s.name).find(|f| {
        f.method_name == "dom"
            && matches!(
                f.kind,
                FunctionKind::Method | FunctionKind::MethodMut | FunctionKind::DeepCopy
            )
            && f.args.len() == 1
            && f.is_receiver_arg(&f.args[0])
            && f.return_type
                .as_deref()
                .map(|r| r.trim() != s.name && records.contains(r.trim()))
                .unwrap_or(false)
    })?;
    Some((
        method_emission_name(f, ir),
        RetPlan::build(f.return_type.as_deref(), ir, records),
    ))
}

impl SmartCtor {
    fn build(s: &StructDef, ir: &CodegenIR, records: &BTreeSet<&str>) -> Option<SmartCtor> {
        let base_func = base_constructor(&s.name, ir)?;
        let mut used: BTreeSet<String> = BTreeSet::new();
        let mut options: Vec<CtorOption> = Vec::new();
        let mut args: Vec<CtorArg> = Vec::new();

        let base = match layout_callback_factory_info(s, ir) {
            Some(info) => {
                let cb = ir
                    .callback_typedefs
                    .iter()
                    .find(|c| wrapper_name(c) == info.callback_wrapper)?;
                let default_func = ir
                    .functions
                    .iter()
                    .find(|f| f.c_name == info.default_c_name)?;
                let mut label = callback_kind_label(&info.callback_wrapper);
                if label.is_empty() {
                    label = sanitize_identifier(&to_snake_case(&base_func.args[0].name));
                }
                used.insert(label.clone());
                let (closure_sig, adapter) = host_fn(cb, ir, records);
                BaseCtor::Layout {
                    label,
                    closure_sig,
                    adapter,
                    factory: layout_factory_fn_name(&info.class_name),
                    default_ctor: method_emission_name(default_func, ir),
                }
            }
            None => {
                let refany_count = base_func
                    .args
                    .iter()
                    .filter(|a| {
                        is_refany_type(&a.type_name, ir) && matches!(a.ref_kind, ArgRefKind::Owned)
                    })
                    .count();
                for a in &base_func.args {
                    if is_refany_type(&a.type_name, ir) && matches!(a.ref_kind, ArgRefKind::Owned) {
                        let label = if refany_count == 1 {
                            "data".to_string()
                        } else {
                            sanitize_identifier(&to_snake_case(&a.name))
                        };
                        used.insert(label.clone());
                        args.push(CtorArg::Model { label });
                        continue;
                    }
                    let plan = ArgPlan::build(a, ir, records);
                    used.insert(plan.id.clone());
                    if plan.scalar {
                        args.push(CtorArg::Positional(plan));
                    } else {
                        args.push(CtorArg::Labelled(plan));
                    }
                }
                BaseCtor::Raw {
                    name: method_emission_name(base_func, ir),
                }
            }
        };

        for f in ir.functions_for_class(&s.name) {
            let Some(opt) = builder_option(f, s, ir, records) else {
                continue;
            };
            // A builder whose label collides with a constructor argument (or
            // an earlier builder) cannot become a second parameter of the
            // same name; it stays reachable as the method itself.
            if !used.insert(opt.label.clone()) {
                continue;
            }
            options.push(opt);
        }

        let finish = dom_conversion(s, ir, records);
        let ret_sig = match &finish {
            Some((_, ret)) => ret.sig(),
            None => "t".to_string(),
        };
        Some(SmartCtor {
            base,
            options,
            args,
            finish,
            ret_sig,
        })
    }

    fn has_positional(&self) -> bool {
        self.args.iter().any(|a| matches!(a, CtorArg::Positional(_)))
    }

    fn signature(&self) -> String {
        let mut atoms: Vec<String> = Vec::new();
        if let BaseCtor::Layout {
            label, closure_sig, ..
        } = &self.base
        {
            atoms.push(format!("?{}:({})", label, closure_sig));
        }
        for o in &self.options {
            match &o.kind {
                OptionKind::Value { sig, .. } => atoms.push(format!("?{}:{}", o.label, sig)),
                OptionKind::Callback { fn_sig, .. } => {
                    atoms.push(format!("?{}:(ref_any * {})", o.label, fn_sig))
                }
            }
        }
        for a in &self.args {
            match a {
                CtorArg::Labelled(p) => atoms.push(format!("{}:{}", p.id, p.sig)),
                CtorArg::Model { label } => atoms.push(format!("{}:ref_any", label)),
                CtorArg::Positional(_) => {}
            }
        }
        for a in &self.args {
            if let CtorArg::Positional(p) = a {
                atoms.push(p.sig.clone());
            }
        }
        if !self.has_positional() {
            atoms.push("unit".to_string());
        }
        format!("val create : {} -> {}", atoms.join(" -> "), self.ret_sig)
    }

    fn emit_implementation(&self, builder: &mut CodeBuilder) {
        let mut params: Vec<String> = Vec::new();
        if let BaseCtor::Layout { label, .. } = &self.base {
            params.push(format!("?{}", label));
        }
        for o in &self.options {
            params.push(format!("?{}", o.label));
        }
        for a in &self.args {
            match a {
                CtorArg::Labelled(p) => params.push(format!("~{}", p.id)),
                CtorArg::Model { label } => params.push(format!("~({} : ref_any)", label)),
                CtorArg::Positional(_) => {}
            }
        }
        for a in &self.args {
            if let CtorArg::Positional(p) = a {
                params.push(p.id.clone());
            }
        }
        if !self.has_positional() {
            params.push("()".to_string());
        }
        builder.line(&format!(
            "let create {} : {} =",
            params.join(" "),
            self.ret_sig
        ));
        builder.indent();
        match &self.base {
            BaseCtor::Raw { name } => {
                let call_args: Vec<String> = self
                    .args
                    .iter()
                    .map(|a| match a {
                        CtorArg::Positional(p) | CtorArg::Labelled(p) => p.id.clone(),
                        // create_raw's RefAny parameter clones it itself.
                        CtorArg::Model { label } => label.clone(),
                    })
                    .collect();
                if call_args.is_empty() {
                    builder.line(&format!("let __obj = {} () in", name));
                } else {
                    builder.line(&format!(
                        "let __obj = {} {} in",
                        name,
                        call_args.join(" ")
                    ));
                }
            }
            BaseCtor::Layout {
                label,
                adapter,
                factory,
                default_ctor,
                ..
            } => {
                builder.line(&format!(
                    "let __obj = (match {} with | Some __f -> {} {} | None -> {} ()) in",
                    label, factory, adapter, default_ctor
                ));
            }
        }
        for o in &self.options {
            match &o.kind {
                OptionKind::Value { method, .. } => builder.line(&format!(
                    "let __obj = (match {} with | Some __v -> {} __obj __v | None -> __obj) in",
                    o.label, method
                )),
                OptionKind::Callback { method, .. } => builder.line(&format!(
                    "let __obj = (match {} with | Some (__d, __f) -> {} __obj __d __f \
                     | None -> __obj) in",
                    o.label, method
                )),
            }
        }
        match &self.finish {
            Some((method, _)) => builder.line(&format!("{} __obj", method)),
            None => builder.line("__obj"),
        }
        builder.dedent();
    }
}

// ----------------------------------------------------------------------------
// RefAny <-> OCaml value
// ----------------------------------------------------------------------------

/// Added to the `RefAny` class module (the IR type with `TypeCategory::RefAny`).
/// A `'a key` is a local exception constructor: `upcast` stores `K.Value v`
/// behind the RefAny's host handle, `downcast` matches it back. Distinct keys
/// never match each other, so a downcast with the wrong key is `None` - the
/// OCaml counterpart of `RefAny::downcast_ref::<T>()` - and needs no
/// `Obj.magic` in user code. Works on every OCaml the package supports (4.14+).
const REFANY_INTERFACE: &str = "\
(* A type witness for 'a: create one per model type, named for error messages. *)
type 'a key
val key : string -> 'a key
(* OCaml value -> RefAny (the engine keeps it alive until the last clone drops). *)
val upcast : 'a key -> 'a -> t
(* RefAny -> OCaml value; [None] if it holds a value of another key. *)
val downcast : 'a key -> t -> 'a option
(* A callback over the typed value: the RefAny is downcast before [f] runs. On a *)
(* mismatch [f] does not run; the error goes to the callback's info.log (Error) *)
(* and the engine keeps its default result (Update.DoNothing, no DOM). *)
val lift : 'a key -> ('a -> 'rest) -> t -> 'rest
(* [upcast] + [lift]: the (data, callback) pair every ~on_<event> option takes. *)
val bind : 'a key -> 'a -> ('a -> 'rest) -> t * (t -> 'rest)";

const REFANY_IMPLEMENTATION: &str = "\
type 'a key = { name : string; inj : 'a -> exn; prj : exn -> 'a option }
let key (type a) (name : string) : a key =
    let module K = struct exception Value of string * a end in
    { name; inj = (fun v -> K.Value (name, v)); prj = (function K.Value (_, v) -> Some v | _ -> None) }
let upcast (k : 'a key) (v : 'a) : t = azul_refany_create (k.inj v)
let downcast (k : 'a key) (r : t) : 'a option =
    match azul_refany_get_exn (Ctypes.addr r.raw) with
    | Some e -> k.prj e
    | None -> None
(* The key name a RefAny's value was upcast with: field 1 of `K.Value (name, v)`. *)
let upcast_name (r : t) : string option =
    match azul_refany_get_exn (Ctypes.addr r.raw) with
    | Some e ->
        let o = Obj.repr e in
        if Obj.size o >= 3 && Obj.is_block (Obj.field o 1) && Obj.tag (Obj.field o 1) = Obj.string_tag
        then Some (Obj.obj (Obj.field o 1) : string) else None
    | None -> None
let lift (k : 'a key) (f : 'a -> 'rest) : t -> 'rest = fun r ->
    match downcast k r with
    | Some v -> f v
    | None ->
        let got = match upcast_name r with
            | Some n -> n
            | None -> \"a RefAny that RefAny.upcast did not create\" in
        raise (Azul_downcast_failed
            (Printf.sprintf \"RefAny downcast failed: expected %s, got %s\" k.name got))
let bind (k : 'a key) (v : 'a) (f : 'a -> 'rest) : t * (t -> 'rest) = (upcast k v, lift k f)";

// ----------------------------------------------------------------------------
// Tag helpers (Dom-shaped classes)
// ----------------------------------------------------------------------------

enum TagKind {
    /// `<tag> ~children`: `create_<tag> ()` folded with `with_child`.
    Container { child_method: String },
    /// `<tag> ?css text`: `create_<tag>_with_text text`, `?css` through
    /// `with_css` when the class has it.
    Text { css_method: Option<String> },
}

struct TagHelper {
    name: String,
    ctor: String,
    kind: TagKind,
}

/// A self-consuming `<name>(self, <arg>) -> Self` builder where `arg`
/// matches `pred`.
fn builder_named<'a>(
    s: &'a StructDef,
    ir: &'a CodegenIR,
    name: &str,
    pred: impl Fn(&FunctionArg) -> bool,
) -> Option<&'a FunctionDef> {
    ir.functions_for_class(&s.name).find(|f| {
        f.method_name == name
            && matches!(
                f.kind,
                FunctionKind::Method | FunctionKind::MethodMut | FunctionKind::DeepCopy
            )
            && f.args.len() == 2
            && f.is_receiver_arg(&f.args[0])
            && matches!(f.args[1].ref_kind, ArgRefKind::Owned)
            && pred(&f.args[1])
            && f.return_type.as_deref().map(str::trim) == Some(s.name.as_str())
    })
}

fn tag_helpers(s: &StructDef, ir: &CodegenIR, taken: &BTreeSet<String>) -> Vec<TagHelper> {
    let returns_class = |f: &FunctionDef| {
        f.return_type.as_deref().map(str::trim) == Some(s.name.as_str())
    };
    // These two builders are matched by NAME on purpose: their shapes are
    // not unique - a class can have several `(self, String) -> Self`
    // builders (`with_id`, `with_class`) and a shape-only match would wire
    // `~css` to whichever the IR lists first. Until api.json marks a builder
    // with a role, the pair stays named.
    // allow-api-name: the child builder, matched by name.
    let with_child = builder_named(s, ir, "with_child", |a| a.type_name.trim() == s.name)
        .map(|f| method_emission_name(f, ir));
    // allow-api-name: the css builder, matched by name (see above).
    let with_css = builder_named(s, ir, "with_css", |a| is_string_type(ir, &a.type_name))
        .map(|f| method_emission_name(f, ir));
    let mut out: Vec<TagHelper> = Vec::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    let mut claim = |name: &str, names: &mut BTreeSet<String>| -> bool {
        !taken.contains(name) && names.insert(name.to_string())
    };
    // Text forms first: they own the bare tag name.
    for f in ir.functions_for_class(&s.name) {
        if !is_ctor_kind(f.kind) || !returns_class(f) || f.args.len() != 1 {
            continue;
        }
        if !is_string_type(ir, &f.args[0].type_name)
            || !matches!(f.args[0].ref_kind, ArgRefKind::Owned)
        {
            continue;
        }
        let Some(tag) = f
            .method_name
            .strip_prefix("create_")
            .and_then(|r| r.strip_suffix("_with_text"))
        else {
            continue;
        };
        let name = sanitize_identifier(&to_snake_case(tag));
        if !claim(&name, &mut names) {
            continue;
        }
        out.push(TagHelper {
            name,
            ctor: method_emission_name(f, ir),
            kind: TagKind::Text {
                css_method: with_css.clone(),
            },
        });
    }
    if let Some(child_method) = with_child {
        for f in ir.functions_for_class(&s.name) {
            if !is_ctor_kind(f.kind) || !returns_class(f) || !f.args.is_empty() {
                continue;
            }
            let Some(tag) = f.method_name.strip_prefix("create_") else {
                continue;
            };
            let name = sanitize_identifier(&to_snake_case(tag));
            if !claim(&name, &mut names) {
                continue;
            }
            out.push(TagHelper {
                name,
                ctor: method_emission_name(f, ir),
                kind: TagKind::Container {
                    child_method: child_method.clone(),
                },
            });
        }
    }
    out
}

impl TagHelper {
    fn signature(&self) -> String {
        match &self.kind {
            TagKind::Container { .. } => {
                format!("val {} : children:t list -> t", self.name)
            }
            TagKind::Text {
                css_method: Some(_),
            } => format!("val {} : ?css:string -> string -> t", self.name),
            TagKind::Text { css_method: None } => format!("val {} : string -> t", self.name),
        }
    }

    fn implementation(&self) -> String {
        match &self.kind {
            TagKind::Container { child_method } => format!(
                "let {} ~children : t = List.fold_left (fun __acc __c -> {} __acc __c) ({} ()) \
                 children",
                self.name, child_method, self.ctor
            ),
            TagKind::Text {
                css_method: Some(css),
            } => format!(
                "let {} ?css text : t = let __d = {} text in (match css with | Some __c -> {} __d \
                 __c | None -> __d)",
                self.name, self.ctor, css
            ),
            TagKind::Text { css_method: None } => {
                format!("let {} text : t = {} text", self.name, self.ctor)
            }
        }
    }
}

// ----------------------------------------------------------------------------
// The per-class module
// ----------------------------------------------------------------------------

struct ClassPlan<'a> {
    s: &'a StructDef,
    ir: &'a CodegenIR,
    module_name: String,
    wrapper: String,
    ffi: String,
    has_wrapper: bool,
    methods: Vec<MethodPlan<'a>>,
    smart: Option<SmartCtor>,
    tags: Vec<TagHelper>,
    /// `get_<field>` / `set_<field>` / `update_<field>` (see `fields`).
    fields: Vec<super::fields::Accessor>,
    /// The memberwise `create` of a record that has no constructor of its own (see `fields`).
    record_create: Option<super::fields::Accessor>,
    /// `of_list`, when the class is a Vec an OCaml list can fill.
    of_list: Option<OfList>,
}

/// The native-list constructor of a Vec class: the `.mli` line and the `.ml` text.
struct OfList {
    signature: String,
    body: Vec<String>,
}

impl OfList {
    /// `of_list`: a Vec built from an OCaml list. `copyFromPtr` clones the items, so the caller
    /// keeps its own. The items are `string`s, `float`s or wrapper records of a class.
    fn build(s: &StructDef, ir: &CodegenIR, records: &BTreeSet<&str>) -> Option<OfList> {
        let list = vec_list(s, ir)?;
        let copy = ocaml_binding_name(&list.copy.c_name);
        let make = if records.contains(s.name.as_str()) {
            format!("make_{}", ocaml_wrapper_type_name(&s.name))
        } else {
            String::new()
        };
        let wrap = |raw: &str| {
            if make.is_empty() {
                raw.to_string()
            } else {
                format!("{make} ({raw})")
            }
        };
        let (item_ty, body): (String, Vec<String>) = match &list.items {
            VecItems::Str => {
                // allow-api-name: the items of a Vec of texts are the API's String class; its
                // delete function frees the temporaries (`copy_from_ptr` clones them).
                let delete = ocaml_binding_name("AzString_delete");
                (
                    "string".to_string(),
                    vec![
                        "let of_list (items : string list) : t =".to_string(),
                        "    let __n = List.length items in".to_string(),
                        "    let __arr = Ctypes.CArray.make az_string (max 1 __n) in".to_string(),
                        "    let __made = List.mapi (fun i s -> let a = azul_az_string s in Ctypes.CArray.set __arr i a; a) items in".to_string(),
                        format!(
                            "    let __ret = {} in",
                            wrap(&format!("{copy} (Ctypes.CArray.start __arr) (Unsigned.Size_t.of_int __n)"))
                        ),
                        format!("    List.iter (fun a -> {delete} (Ctypes.addr a)) __made;"),
                        "    __ret".to_string(),
                    ],
                )
            }
            VecItems::Prim(p) if p == "f32" || p == "f64" => {
                let ctype = if p == "f32" { "Ctypes.float" } else { "Ctypes.double" };
                (
                    "float".to_string(),
                    vec![
                        "let of_list (items : float list) : t =".to_string(),
                        format!("    let __arr = Ctypes.CArray.of_list {ctype} items in"),
                        format!(
                            "    {}",
                            wrap(&format!(
                                "{copy} (Ctypes.to_voidp (Ctypes.CArray.start __arr)) (Unsigned.Size_t.of_int (Ctypes.CArray.length __arr))"
                            ))
                        ),
                    ],
                )
            }
            VecItems::Wrapper(item) | VecItems::Raw(item) if !records.contains(item.as_str()) => {
                // a plain struct has no record: the list holds the ctypes structures
                let elem_ffi = ocaml_ffi_type_name(item);
                (
                    format!("{elem_ffi} Ctypes.structure"),
                    vec![
                        format!("let of_list (items : {elem_ffi} Ctypes.structure list) : t ="),
                        "    let __n = List.length items in".to_string(),
                        format!("    let __arr = Ctypes.CArray.make {elem_ffi} (max 1 __n) in"),
                        "    List.iteri (fun i x -> Ctypes.CArray.set __arr i x) items;".to_string(),
                        format!(
                            "    {}",
                            wrap(&format!("{copy} (Ctypes.CArray.start __arr) (Unsigned.Size_t.of_int __n)"))
                        ),
                    ],
                )
            }
            VecItems::Wrapper(item) if records.contains(item.as_str()) => {
                let rec_ty = ocaml_wrapper_type_name(item);
                let elem_ffi = ocaml_ffi_type_name(item);
                (
                    rec_ty.clone(),
                    vec![
                        format!("let of_list (items : {rec_ty} list) : t ="),
                        "    let __n = List.length items in".to_string(),
                        format!("    let __arr = Ctypes.CArray.make {elem_ffi} (max 1 __n) in"),
                        format!("    List.iteri (fun i (x : {rec_ty}) -> Ctypes.CArray.set __arr i x.raw) items;"),
                        format!(
                            "    {}",
                            wrap(&format!("{copy} (Ctypes.CArray.start __arr) (Unsigned.Size_t.of_int __n)"))
                        ),
                    ],
                )
            }
            _ => return None,
        };
        Some(OfList {
            signature: format!("val of_list : {item_ty} list -> t"),
            body,
        })
    }
}

impl<'a> ClassPlan<'a> {
    fn build(
        s: &'a StructDef,
        ir: &'a CodegenIR,
        config: &CodegenConfig,
        records: &BTreeSet<&str>,
    ) -> ClassPlan<'a> {
        let methods: Vec<MethodPlan<'a>> = ir
            .functions_for_class(&s.name)
            .filter(|f| !f.kind.is_trait_function())
            .map(|f| MethodPlan::build(f, &s.name, ir, records))
            .collect();
        let smart = SmartCtor::build(s, ir, records);
        let mut taken: BTreeSet<String> = methods.iter().map(|m| m.name.clone()).collect();
        // Reserved so a tag helper cannot shadow one. Every name below is
        // an OCaml value this emitter defines itself on each class module;
        // none is read from api.json.
        for fixed in [
            "create",
            "equal",
            "hash",
            // allow-api-name: our own `to_string`.
            "to_string",
            // allow-api-name: our own debug-string fallbacks.
            "debug_string",
            "to_dbg_string",
            "compare",
            "partial_compare",
            "to_list",
            "of_list",
            // allow-api-name: our own `to_array`.
            "to_array",
        ] {
            taken.insert(fixed.to_string());
        }
        let tags = tag_helpers(s, ir, &taken);
        // Field accessors come last: every api.json method and helper above
        // keeps its name, an accessor that would shadow one is renamed.
        for t in &tags {
            taken.insert(t.name.clone());
        }
        let fields = super::fields::field_accessors(
            s,
            ir,
            config,
            records,
            records.contains(s.name.as_str()),
            &mut taken,
        );
        let record_create = if smart.is_some() {
            None
        } else {
            super::fields::record_create(s, ir, config, records)
        };
        ClassPlan {
            s,
            ir,
            module_name: ocaml_module_name(&s.name),
            wrapper: ocaml_wrapper_type_name(&s.name),
            ffi: ocaml_ffi_type_name(&s.name),
            has_wrapper: records.contains(s.name.as_str()),
            methods,
            smart,
            tags,
            fields,
            record_create,
            of_list: OfList::build(s, ir, records),
        }
    }

    fn type_line(&self) -> String {
        if self.has_wrapper {
            format!("type t = {}", self.wrapper)
        } else {
            format!("type t = {} Ctypes.structure", self.ffi)
        }
    }

    fn emit_interface(&self, builder: &mut CodeBuilder) {
        let (s, ir) = (self.s, self.ir);
        builder.line(&format!("module {} : sig", self.module_name));
        builder.indent();
        builder.line(&self.type_line());
        if matches!(s.category, TypeCategory::String) {
            // Plain comment, not a docstring: a docstring here would be an
            // "ambiguous documentation comment" (escalated to error).
            builder.line("(* Decode the wrapped UTF-8 bytes into an OCaml string. *)");
            builder.line("val to_string : t -> string");
        }
        for m in &self.methods {
            builder.line(&m.signature());
        }
        if let Some(smart) = &self.smart {
            builder.line("(* Smart constructor: optional builders, labelled composites. *)");
            builder.line(&smart.signature());
        }
        if let Some(create) = &self.record_create {
            builder.line("(* Builds the value from its field values and takes them over. *)");
            builder.line(&create.sig);
        }
        for t in &self.tags {
            builder.line(&t.signature());
        }
        if !self.fields.is_empty() {
            builder.line("(* Field accessors: get = an independent copy, set = release the old *)");
            builder.line("(* value then move the new one in, update = edit nested fields in place. *)");
        }
        for a in &self.fields {
            builder.line(&a.sig);
        }
        if is_refany_type(&s.name, ir) {
            for l in REFANY_INTERFACE.lines() {
                builder.line(l);
            }
        }
        // The `.mli` SEALS the module: the implementation defines these, and
        // without the `val` a consumer can reach none of them. Same
        // predicates both sides so the two cannot drift.
        if ocaml_has_equal(s, ir) {
            builder.line("(* Equality routed through the C ABI. *)");
            builder.line("val equal : t -> t -> bool");
        }
        if ocaml_has_hash(s, ir) {
            builder.line("(* Hash routed through the C ABI. *)");
            builder.line("val hash : t -> int");
        }
        if let Some(name) = ocaml_debug_string_name(s, ir) {
            builder.line("(* Debug rendering routed through the C ABI. *)");
            builder.line(&format!("val {} : t -> string", name));
        }
        if ocaml_has_compare(s, ir) {
            builder.line("(* Total order routed through the C ABI; OCaml convention. *)");
            builder.line("val compare : t -> t -> int");
        }
        if ocaml_has_partial_compare(s, ir) {
            builder.line("(* Partial order routed through the C ABI; None = incomparable. *)");
            builder.line("val partial_compare : t -> t -> int option");
        }
        emit_ocaml_vec_to_list_signature_if_vec(builder, s, ir);
        emit_ocaml_vec_to_array_signature_if_primitive(builder, s);
        if let Some(of_list) = &self.of_list {
            builder.line("(* A Vec of the items of an OCaml list; the items are cloned. *)");
            builder.line(&of_list.signature);
        }
        builder.dedent();
        builder.line("end");
        builder.blank();
    }

    fn emit_implementation(&self, builder: &mut CodeBuilder) {
        let (s, ir) = (self.s, self.ir);
        builder.line(&format!("module {} = struct", self.module_name));
        builder.indent();
        builder.line(&self.type_line());

        // AzString gets a `to_string` helper that decodes the wrapped UTF-8
        // bytes. AzString's C-side layout is `{ vec: AzU8Vec }`, AzU8Vec is
        // `{ ptr, len, cap, destructor }`; the field accessors come from
        // types.rs.
        if matches!(s.category, TypeCategory::String) {
            builder.line("(* Decode the wrapped UTF-8 bytes into an OCaml string. *)");
            builder.line("let to_string (self : t) : string =");
            builder.indent();
            builder.line("let raw = self.raw in");
            builder.line("let vec = Ctypes.getf raw az_string_field_vec in");
            builder.line("let vec_ptr = Ctypes.getf vec az_u8_vec_field_ptr in");
            builder.line(
                "let vec_len = Unsigned.Size_t.to_int (Ctypes.getf vec az_u8_vec_field_len) in",
            );
            builder.line("if Ctypes.is_null vec_ptr || vec_len = 0 then \"\"");
            builder.line(
                "else Ctypes.string_from_ptr (Ctypes.from_voidp Ctypes.char vec_ptr) \
                 ~length:vec_len",
            );
            builder.dedent();
            builder.blank();
        }

        for m in &self.methods {
            for d in &m.func.doc {
                builder.line(&format!("(* {} *)", sanitize_doc(d)));
            }
            builder.line(&m.implementation(self.has_wrapper));
        }

        if let Some(smart) = &self.smart {
            builder.line("(* Smart constructor: optional builders, labelled composites. *)");
            smart.emit_implementation(builder);
        }
        if let Some(create) = &self.record_create {
            builder.line("(* Builds the value from its field values and takes them over. *)");
            emit_accessor(builder, create);
        }
        for t in &self.tags {
            builder.line(&t.implementation());
        }
        for a in &self.fields {
            emit_accessor(builder, a);
        }
        if is_refany_type(&s.name, ir) {
            for l in REFANY_IMPLEMENTATION.lines() {
                builder.line(l);
            }
        }

        emit_ocaml_eq_hash_if_supported(builder, s, ir, self.has_wrapper);
        emit_ocaml_compare_if_supported(builder, s, ir, self.has_wrapper);
        emit_ocaml_partial_compare_if_supported(builder, s, ir, self.has_wrapper);
        emit_ocaml_to_string_if_supported(builder, s, ir, self.has_wrapper);
        emit_ocaml_vec_to_list_if_vec(builder, s, ir, self.has_wrapper);
        emit_ocaml_vec_to_array_if_primitive(builder, s, self.has_wrapper);
        if let Some(of_list) = &self.of_list {
            builder.line("(* A Vec of the items of an OCaml list; the items are cloned. *)");
            for l in &of_list.body {
                builder.line(l);
            }
        }

        builder.dedent();
        builder.line("end");
        builder.blank();
    }
}

/// The lines of one accessor: a leading `>` marks a body line, one level deeper than the header.
fn emit_accessor(builder: &mut CodeBuilder, a: &super::fields::Accessor) {
    for l in &a.body {
        match l.strip_prefix('>') {
            Some(inner) => {
                builder.indent();
                builder.line(inner);
                builder.dedent();
            }
            None => builder.line(l),
        }
    }
}

// ============================================================================
// Vec helpers, derive helpers
// ============================================================================

/// V7 (OCaml) — `.mli` signature for `to_list` when this struct is a Vec
/// wrapper (`TypeCategory::Vec`) AND the element type has a `_clone`
/// export OR is a primitive type. Returns the raw FFI element type;
/// users wrap manually via the element module's `make_*` if needed
/// (the module-emit order doesn't guarantee the element wrapper
/// module is in scope when the Vec module is being declared).
fn emit_ocaml_vec_to_list_signature_if_vec(
    builder: &mut CodeBuilder,
    s: &StructDef,
    ir: &CodegenIR,
) {
    let Some(spec) = detect_vec_to_list_shape(s, ir) else {
        return;
    };
    builder.line(&format!(
        "(* Yield a Lua-style {} list cloned out of the Vec — each element is *)",
        spec.return_doc
    ));
    builder.line("(* an independent heap allocation that survives the Vec being closed. *)");
    builder.line(&format!("val to_list : t -> {}", spec.return_type));
}

/// V7 (OCaml) — `.ml` implementation for `to_list`. Walks the Vec's
/// ptr/len fields, clones each element (when available) into a fresh
/// allocation, returns an OCaml list. Per-element shape matches Lua's
/// `to_lua_array` clone-via path (`lang_lua/wrappers.rs:244-311`).
fn emit_ocaml_vec_to_list_if_vec(
    builder: &mut CodeBuilder,
    s: &StructDef,
    ir: &CodegenIR,
    has_wrapper: bool,
) {
    let Some(spec) = detect_vec_to_list_shape(s, ir) else {
        return;
    };
    let vec_snake = ocaml_ffi_type_name(&s.name);
    let self_t = if has_wrapper { "self.raw" } else { "self" };

    builder.line(&format!(
        "(* Clone each element into an OCaml {} list. *)",
        spec.return_doc
    ));
    builder.line(&format!("let to_list (self : t) : {} =", spec.return_type));
    builder.indent();
    builder.line(&format!(
        "let __ptr = Ctypes.getf {} {}_field_ptr in",
        self_t, vec_snake
    ));
    builder.line(&format!(
        "let __len = Unsigned.Size_t.to_int (Ctypes.getf {} {}_field_len) in",
        self_t, vec_snake
    ));
    builder.line("if Ctypes.is_null __ptr || __len = 0 then []");
    builder.line("else");
    builder.indent();
    builder.line("let rec __aux i acc =");
    builder.indent();
    builder.line("if i < 0 then acc");
    builder.line("else");
    builder.indent();
    builder.line(&format!("let __elem = {} in", spec.element_expr));
    builder.line("__aux (i - 1) (__elem :: acc)");
    builder.dedent();
    builder.dedent();
    builder.line("in __aux (__len - 1) []");
    builder.dedent();
    builder.dedent();
    builder.blank();
}

/// Per-element extraction recipe for a Vec to_list emitter. Built once
/// from the IR; used by both signature and impl emitters so the .mli
/// and .ml stay consistent.
struct VecToListSpec {
    /// OCaml return type after `t ->` in the val-declaration / let-impl.
    /// `int list`, `float list`, `az_dom Ctypes.structure list`, etc.
    return_type: String,
    /// Short human description for the docstring (`"int"`, `"AzDom"`).
    return_doc: String,
    /// OCaml expression that yields the i-th element of the Vec (uses
    /// `__ptr` and `i` as free variables). Either a primitive deref or
    /// a `c_AzElem_clone` invocation.
    element_expr: String,
}

/// Decide what shape `to_list` should take for this struct. Returns
/// `None` when the struct isn't a Vec, when we can't detect the
/// element type, or when the element has no `_clone` export AND isn't
/// a primitive (we don't want to emit a dangling-by-design iterator).
fn detect_vec_to_list_shape(s: &StructDef, ir: &CodegenIR) -> Option<VecToListSpec> {
    // `TypeCategory::Vec` is unreliable: the IR builder only stamps it
    // on the four "C-API direct" Vec types (`AzU8Vec`, `AzStringVec`,
    // `AzGLuintVec`, `AzGLintVec`) plus on non-Vec C-API-direct types
    // like `StringMenuItem` (`ir_builder.rs:2225-2254`). For the dozens
    // of `Az<X>Vec` types that fall through to `TypeCategory::Regular`
    // we'd skip emission. Use the actual struct layout instead — Vecs
    // are uniformly `{ ptr: *const T, len: usize, cap: usize, destructor }`.
    let first = s.fields.first()?;
    let second = s.fields.get(1)?;
    if first.name != "ptr" || !matches!(first.ref_kind, FieldRefKind::Ptr | FieldRefKind::PtrMut) {
        return None;
    }
    if second.name != "len" || second.type_name.trim() != "usize" {
        return None;
    }
    let elem_rust = first.type_name.trim().to_string();

    // Skip primitive elements: the field accessor's ptr type is
    // `ptr void` (the OCaml types codegen drops to that fallback when
    // the element isn't an `az_<X>` ctype view), so a raw `!@(__ptr +@ i)`
    // dereferences a void pointer to `unit`. Untangling that needs a
    // per-primitive `Ctypes.from_voidp <view>` cast and a Ctypes-native
    // return type (`Unsigned.UInt8.t list` etc.), which falls outside
    // the V7 handoff scope ("per-element clone via `c_AzElem_clone`").
    // The four primitive-keyed Vecs (`U8Vec`, `U32Vec`, `F32Vec`, …)
    // get a follow-up entry in `VEC_ITERATOR_PLAN_2026_05_15.md`.
    if ocaml_primitive_for_rust(&elem_rust).is_some() {
        return None;
    }

    // A RECURSIVE element is emitted as an opaque pointer
    // (`type az_xml_node_child = (unit, [ `C ]) Ctypes_static.pointer`), not a
    // `Ctypes.structure`, so this helper's `structure list` shape does not
    // type-check against it. `ocamlfind ocamlc` catches it:
    //   This expression has type az_xml_node_child list
    //   but an expression was expected of type
    //     az_xml_node_child Ctypes.structure list
    // These Vecs became eligible only once the recursive-type carve-out let
    // their element export `_clone`; the carve-out is right, this helper just
    // does not apply to a pointer-shaped element.
    if ir
        .find_struct(&elem_rust)
        .is_some_and(|e| e.category == TypeCategory::Recursive)
        || ir
            .find_enum(&elem_rust)
            .is_some_and(|e| e.category == TypeCategory::Recursive)
    {
        return None;
    }

    // Wrapper-class element: call `Az<Elem>_clone` so the yielded
    // element owns independent heap allocations. Without `_clone` we
    // skip — handing the user a `Ctypes.structure` over the Vec's
    // internal buffer would dangle as soon as the Vec is closed.
    let has_clone = ir.functions_for_class(&elem_rust).any(|f| matches!(f.kind, FunctionKind::DeepCopy));
    if !has_clone {
        return None;
    }
    let elem_ffi = ocaml_ffi_type_name(&elem_rust);
    let clone_binding = ocaml_binding_name(&format!("Az{}_clone", elem_rust));
    Some(VecToListSpec {
        return_type: format!("{} Ctypes.structure list", elem_ffi),
        return_doc: format!("Az{}", elem_rust),
        // `Ctypes.(+@) __ptr i` is pointer arithmetic — element-sized
        // offset from `__ptr`. The clone returns the struct by value
        // so the list entry is independent of the Vec's backing buffer.
        element_expr: format!("{} (Ctypes.(+@) __ptr i)", clone_binding),
    })
}

/// Map a primitive Rust type name to its OCaml-native equivalent + a
/// short doc word. Returns `None` for non-primitive types.
fn ocaml_primitive_for_rust(rust: &str) -> Option<(&'static str, &'static str)> {
    Some(match rust {
        "bool" => ("bool", "bool"),
        "u8" | "i8" | "u16" | "i16" | "u32" | "i32" | "usize" | "isize" => ("int", "int"),
        "u64" => ("Unsigned.uint64", "uint64"),
        "i64" => ("Signed.int64", "int64"),
        "f32" | "f64" => ("float", "float"),
        _ => return None,
    })
}

/// V7.2 (OCaml) — per-primitive-Vec emission recipe. Built once from
/// the IR; consumed by both signature and impl emitters so the .mli
/// and .ml agree on naming + types.
struct PrimVecArraySpec {
    /// OCaml return type after `t ->` (`bytes`, `int array`, `float array`).
    return_type: &'static str,
    /// Short doc word (`Bytes.t`, `int array`, `float array`).
    return_doc: &'static str,
    /// Ctypes view value used by `Ctypes.from_voidp <view> ptr`.
    ctypes_view: &'static str,
    /// OCaml expression mapping a single read element to the
    /// return-element type. `__elem` is the bound `let` over the
    /// ith read. Use `__elem` verbatim when no conversion needed.
    elem_to_ocaml: &'static str,
}

/// Decide what shape `to_array` should take for this struct. Returns
/// `None` when the struct isn't a Vec OR the element type isn't a
/// primitive (the wrapper-element path handles those via `to_list`).
fn detect_primitive_vec_array_shape(s: &StructDef) -> Option<PrimVecArraySpec> {
    // Same layout probe as `detect_vec_to_list_shape`: first field
    // must be `ptr` with a pointer ref_kind, second must be `len:
    // usize`. This catches the real Az<X>Vec types and rejects the
    // `TypeCategory::Vec`-tagged non-Vec sentinels (StringMenuItem,
    // InstantPtr, …).
    let first = s.fields.first()?;
    let second = s.fields.get(1)?;
    if first.name != "ptr" || !matches!(first.ref_kind, FieldRefKind::Ptr | FieldRefKind::PtrMut) {
        return None;
    }
    if second.name != "len" || second.type_name.trim() != "usize" {
        return None;
    }
    let elem_rust = first.type_name.trim();
    Some(match elem_rust {
        "u8" => PrimVecArraySpec {
            return_type: "bytes",
            return_doc: "Bytes.t",
            ctypes_view: "Ctypes.uint8_t",
            // u8 array decodes naturally to OCaml's `bytes` via
            // string_from_ptr + Bytes.of_string. Handled inline in
            // the emitter (special-cased) — the per-element formula
            // here is unused for u8.
            elem_to_ocaml: "",
        },
        "i8" => PrimVecArraySpec {
            return_type: "int array",
            return_doc: "int array",
            ctypes_view: "Ctypes.int8_t",
            elem_to_ocaml: "__elem",
        },
        "u16" => PrimVecArraySpec {
            return_type: "int array",
            return_doc: "int array",
            ctypes_view: "Ctypes.uint16_t",
            elem_to_ocaml: "Unsigned.UInt16.to_int __elem",
        },
        "i16" => PrimVecArraySpec {
            return_type: "int array",
            return_doc: "int array",
            ctypes_view: "Ctypes.int16_t",
            elem_to_ocaml: "__elem",
        },
        "u32" => PrimVecArraySpec {
            return_type: "int array",
            return_doc: "int array",
            ctypes_view: "Ctypes.uint32_t",
            elem_to_ocaml: "Unsigned.UInt32.to_int __elem",
        },
        "i32" => PrimVecArraySpec {
            return_type: "int array",
            return_doc: "int array",
            ctypes_view: "Ctypes.int32_t",
            elem_to_ocaml: "Signed.Int32.to_int __elem",
        },
        "u64" => PrimVecArraySpec {
            return_type: "Unsigned.UInt64.t array",
            return_doc: "uint64 array",
            ctypes_view: "Ctypes.uint64_t",
            elem_to_ocaml: "__elem",
        },
        "i64" => PrimVecArraySpec {
            return_type: "Signed.Int64.t array",
            return_doc: "int64 array",
            ctypes_view: "Ctypes.int64_t",
            elem_to_ocaml: "__elem",
        },
        "f32" => PrimVecArraySpec {
            return_type: "float array",
            return_doc: "float array",
            ctypes_view: "Ctypes.float",
            elem_to_ocaml: "__elem",
        },
        "f64" => PrimVecArraySpec {
            return_type: "float array",
            return_doc: "float array",
            ctypes_view: "Ctypes.double",
            elem_to_ocaml: "__elem",
        },
        _ => return None,
    })
}

/// V7.2 (OCaml) — `.mli` signature for `to_array` on primitive-element
/// Vecs. u8 surfaces as `bytes`; all other integer Vecs as `int array`
/// (lossy-narrowed for u64 — see the spec); float Vecs as `float array`.
fn emit_ocaml_vec_to_array_signature_if_primitive(builder: &mut CodeBuilder, s: &StructDef) {
    let Some(spec) = detect_primitive_vec_array_shape(s) else {
        return;
    };
    builder.line(&format!(
        "(* Bulk-copy the Vec's elements into an OCaml-native {}. *)",
        spec.return_doc
    ));
    builder.line(&format!("val to_array : t -> {}", spec.return_type));
}

/// V7.2 (OCaml) — `.ml` implementation for `to_array`. Casts the
/// void-pointer field to the typed Ctypes view, then either
/// `string_from_ptr` (u8 → bytes) or `Array.init` (all others).
fn emit_ocaml_vec_to_array_if_primitive(
    builder: &mut CodeBuilder,
    s: &StructDef,
    has_wrapper: bool,
) {
    let Some(spec) = detect_primitive_vec_array_shape(s) else {
        return;
    };
    let vec_snake = ocaml_ffi_type_name(&s.name);
    let self_t = if has_wrapper { "self.raw" } else { "self" };
    let is_u8 = spec.ctypes_view == "Ctypes.uint8_t";

    builder.line(&format!(
        "(* Bulk-copy the Vec's elements into an OCaml-native {}. *)",
        spec.return_doc
    ));
    builder.line(&format!("let to_array (self : t) : {} =", spec.return_type));
    builder.indent();
    builder.line(&format!(
        "let __ptr = Ctypes.getf {} {}_field_ptr in",
        self_t, vec_snake
    ));
    builder.line(&format!(
        "let __len = Unsigned.Size_t.to_int (Ctypes.getf {} {}_field_len) in",
        self_t, vec_snake
    ));
    if is_u8 {
        // u8 → bytes: `Ctypes.string_from_ptr` copies `__len` bytes
        // from the casted `char ptr` and returns an OCaml string;
        // wrap with `Bytes.of_string` so the signature gives `bytes`
        // (mutable byte array, matching Java/Kotlin/C# `byte[]`).
        builder.line("if Ctypes.is_null __ptr || __len = 0 then Bytes.empty");
        builder.line(
            "else Bytes.of_string (Ctypes.string_from_ptr (Ctypes.from_voidp Ctypes.char __ptr) \
             ~length:__len)",
        );
    } else {
        builder.line(&"if Ctypes.is_null __ptr || __len = 0 then [||]".to_string());
        builder.line("else");
        builder.indent();
        builder.line(&format!(
            "let __typed = Ctypes.from_voidp {} __ptr in",
            spec.ctypes_view
        ));
        builder.line("Array.init __len (fun i ->");
        builder.indent();
        builder.line("let __elem = Ctypes.(!@) (Ctypes.(+@) __typed i) in");
        builder.line(&format!("{})", spec.elem_to_ocaml));
        builder.dedent();
        builder.dedent();
    }
    builder.dedent();
    builder.blank();
}

/// The per-module debug-string helper routed through
/// `Az<X>_toDbgString`, under the name `ocaml_debug_string_name` picks
/// (`to_string`, or `debug_string` where the class already owns that
/// name with a different function). It decodes the returned AzString
/// with the same `string_from_ptr` pattern `String.to_string` uses, and
/// frees it: the C side returns it by value and nothing else owns it.
fn emit_ocaml_to_string_if_supported(
    builder: &mut CodeBuilder,
    s: &StructDef,
    ir: &CodegenIR,
    has_wrapper: bool,
) {
    let Some(name) = ocaml_debug_string_name(s, ir) else {
        return;
    };
    let dbg_sym = format!("Az{}_toDbgString", s.name);
    let self_t = if has_wrapper { "t.raw" } else { "t" };
    let raw_dbg = ocaml_binding_name(&dbg_sym);
    let raw_string_delete = string_delete_binding(ir).unwrap_or_default();
    builder.line(&format!("(* String repr routed through {}. *)", dbg_sym));
    builder.line(&format!("let {} (t : t) : string =", name));
    builder.indent();
    builder.line(&format!(
        "let __s = {} (Ctypes.addr {}) in",
        raw_dbg, self_t
    ));
    builder.line("let vec = Ctypes.getf __s az_string_field_vec in");
    builder.line("let vec_ptr = Ctypes.getf vec az_u8_vec_field_ptr in");
    builder.line("let vec_len = Unsigned.Size_t.to_int (Ctypes.getf vec az_u8_vec_field_len) in");
    builder.line(
        "let __out = if Ctypes.is_null vec_ptr || vec_len = 0 then \"\" else \
         Ctypes.string_from_ptr (Ctypes.from_voidp Ctypes.char vec_ptr) ~length:vec_len in",
    );
    // The AzString returned by value from toDbgString owns a heap
    // buffer; nothing else ever frees it (no wrapper, no finaliser).
    // Consume it here — the bytes were copied into __out above.
    builder.line(&format!("{} (Ctypes.addr __s);", raw_string_delete));
    builder.line("__out");
    builder.dedent();
    builder.blank();
}

/// Phase I.2.8 (OCaml): emit `equal` + `hash` module helpers routed
/// through the C-ABI `_partialEq` / `_hash` exports. Pure type-driven.
fn emit_ocaml_eq_hash_if_supported(
    builder: &mut CodeBuilder,
    s: &StructDef,
    ir: &CodegenIR,
    has_wrapper: bool,
) {
    let eq_sym = format!("Az{}_partialEq", s.name);
    let has_eq = s.traits.is_partial_eq && ir.has_function(&eq_sym);
    let hash_sym = format!("Az{}_hash", s.name);
    let has_hash = s.traits.is_hash && ir.has_function(&hash_sym);

    let self_a = if has_wrapper { "a.raw" } else { "a" };
    let self_b = if has_wrapper { "b.raw" } else { "b" };
    let self_t = if has_wrapper { "t.raw" } else { "t" };
    let raw_eq = ocaml_binding_name(&eq_sym);
    let raw_hash = ocaml_binding_name(&hash_sym);

    if has_eq {
        builder.line(&format!("(* Equality routed through {}. *)", eq_sym));
        builder.line("let equal (a : t) (b : t) : bool =");
        builder.indent();
        builder.line(&format!(
            "{} (Ctypes.addr {}) (Ctypes.addr {})",
            raw_eq, self_a, self_b
        ));
        builder.dedent();
        builder.blank();
    }

    if has_hash {
        builder.line(&format!("(* Hash routed through {}. *)", hash_sym));
        builder.line("let hash (t : t) : int =");
        builder.indent();
        builder.line(&format!(
            "Unsigned.UInt64.to_int ({} (Ctypes.addr {}))",
            raw_hash, self_t
        ));
        builder.dedent();
        builder.blank();
    }
}

// ============================================================================
// Polymorphic-variant signature for tagged unions
// ============================================================================

fn emit_union_variant_interface(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    config: &CodegenConfig,
    belongs: &dyn Fn(&str) -> bool,
) {
    let mut emitted_header = false;
    for e in ir.enums.iter().filter(|e| belongs(&e.name)) {
        if !config.should_include_type(&e.name) {
            continue;
        }
        if !e.is_union {
            continue;
        }
        if !e.generic_params.is_empty() {
            continue;
        }
        if matches!(
            e.category,
            TypeCategory::Recursive
                | TypeCategory::DestructorOrClone
                | TypeCategory::GenericTemplate
        ) {
            continue;
        }
        if !emitted_header {
            builder.line("(* Polymorphic-variant views for tagged-union enums. The actual *)");
            builder.line("(* payload conversion lives in the implementation; here we expose *)");
            builder.line("(* the variant signature for pattern-matching. *)");
            emitted_header = true;
        }
        let view_name = format!("{}_view", ocaml_ffi_type_name(&e.name));
        builder.line(&format!("type {} = ", view_name));
        builder.indent();
        let mut first = true;
        for v in &e.variants {
            let lit = polymorphic_variant_literal(&v.name);
            let line = match &v.kind {
                EnumVariantKind::Unit => format!("`{}", lit),
                EnumVariantKind::Tuple(_) | EnumVariantKind::Struct(_) => {
                    // Payload-bearing variants are surfaced as opaque
                    // ints (offset into the FFI payload). Users go
                    // through the FFI struct directly when they need
                    // typed payload access.
                    format!("`{} of int", lit)
                }
            };
            if first {
                builder.line(&format!("[ {}", line));
                first = false;
            } else {
                builder.line(&format!("| {}", line));
            }
        }
        builder.line("]");
        builder.dedent();
    }
}


// ============================================================================
// Helpers
// ============================================================================

/// Pick an idiomatic OCaml method name from the api.json method name.
/// `new` is renamed to `create` (OCaml's `new` is a class-related
/// keyword; even though we don't use OCaml classes, `create` reads
/// better and matches the C# / Ada conventions).
fn idiomatic_method_name(method_name: &str) -> String {
    let snake = to_snake_case(method_name);
    if snake == "new" {
        return "create".to_string();
    }
    sanitize_identifier(&snake)
}

/// The name a method is emitted under, used by BOTH the `.mli` and the `.ml`
/// emitters (they must agree).
///
/// The class's base constructor (`create`, or `new` when there is no
/// `create` — see `base_constructor`) is emitted as `create_raw`: the smart
/// `create` takes the plain name. Everything else is the snake-cased api.json
/// name with the reserved-word guard (so a `new` next to a literal `create`
/// becomes `new_`).
fn method_emission_name(func: &FunctionDef, ir: &CodegenIR) -> String {
    if is_base_constructor(func, ir) {
        return "create_raw".to_string();
    }
    sanitize_identifier(&to_snake_case(&func.method_name))
}

/// Produce a polymorphic-variant tag literal. Backticks come from the
/// caller; this function ensures the tag itself is a valid OCaml
/// identifier (must start uppercase or be an identifier-like token).
fn polymorphic_variant_literal(name: &str) -> String {
    // Polymorphic variants accept any capitalised identifier.
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_uppercase() => name.to_string(),
        Some(c) => {
            let mut out = String::with_capacity(name.len());
            out.extend(c.to_uppercase());
            out.push_str(chars.as_str());
            out
        }
        None => "Empty".to_string(),
    }
}


// ============================================================================
// Enum modules (the `azul_enums_<module>.ml` layer)
// ============================================================================

/// The derive capabilities a tagged-union enum exports, as a module
/// `type t = az_x Ctypes.structure` + `equal` / `hash` / `to_string` /
/// `compare` / `partial_compare` / `clone` / `default`.
fn emit_union_enum_module(
    builder: &mut CodeBuilder,
    e: &EnumDef,
    ir: &CodegenIR,
    records: &BTreeSet<&str>,
) {
    emit_value_module(builder, ir, &e.name, records);
}

/// The module of one by-value C type that is NOT a wrapper record: a
/// tagged union, or a monomorphized generic alias that is one
/// (`LayoutClearValue = CssPropertyValue<LayoutClear>` is
/// `union AzLayoutClearValue` in azul.h).
///
/// These types have no record and so no finaliser, and nothing else in
/// the binding wraps them, so the module carries everything azul.h
/// exports for the type: the derives it declares, its `delete`, and its
/// variant constructors.
fn emit_value_module(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    class: &str,
    records: &BTreeSet<&str>,
) {
    let caps: Vec<&FunctionDef> = ir
        .functions_for_class(class)
        .filter(|f| derive_value_name(f.kind).is_some())
        .collect();
    // Anything at all to put in the module: a derive, a variant
    // constructor, or one of the class's own api.json entry points.
    let has_members = ir.functions_for_class(class).any(|f| {
        matches!(
            f.kind,
            FunctionKind::EnumVariantConstructor
                | FunctionKind::Constructor
                | FunctionKind::StaticMethod
                | FunctionKind::Method
                | FunctionKind::MethodMut
        )
    });
    if caps.is_empty() && !has_members {
        return;
    }
    let module = ocaml_module_name(class);
    let ffi = ocaml_ffi_type_name(class);
    builder.line(&format!("module {} = struct", module));
    builder.indent();
    builder.line(&format!("type t = {} Ctypes.structure", ffi));
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut seen: Vec<FunctionKind> = Vec::new();
    for f in caps {
        if seen.contains(&f.kind) {
            continue;
        }
        seen.push(f.kind);
        // The name this derive takes, so a variant constructor of the same
        // name below is renamed instead of silently shadowing it.
        if let Some(n) = derive_value_name(f.kind) {
            taken.insert(n.to_string());
        }
        let raw = ocaml_binding_name(&f.c_name);
        match f.kind {
            FunctionKind::Delete => emit_union_free(builder, &raw),
            FunctionKind::Default => builder.line(&format!("let default () : t = {} ()", raw)),
            FunctionKind::DeepCopy => {
                builder.line(&format!("let clone (t : t) : t = {} (Ctypes.addr t)", raw))
            }
            FunctionKind::PartialCmp => {
                // NOT `compare`: the ABI answers 255 for "incomparable", and a
                // total `compare` has no honest value for that.
                builder.line("let partial_compare (a : t) (b : t) : int option =");
                builder.indent();
                builder.line(&format!(
                    "match Unsigned.UInt8.to_int ({} (Ctypes.addr a) (Ctypes.addr b)) with",
                    raw
                ));
                builder.line("| 0 -> Some (-1)");
                builder.line("| 1 -> Some 0");
                builder.line("| 2 -> Some 1");
                builder.line("| _ -> None");
                builder.dedent();
            }
            FunctionKind::Cmp => {
                // 0 = Less, 1 = Equal, 2 = Greater on the C side; OCaml's
                // `compare` wants negative / zero / positive.
                builder.line("let compare (a : t) (b : t) : int =");
                builder.indent();
                builder.line(&format!(
                    "match Unsigned.UInt8.to_int ({} (Ctypes.addr a) (Ctypes.addr b)) with",
                    raw
                ));
                builder.line("| 0 -> -1");
                builder.line("| 1 -> 0");
                builder.line("| _ -> 1");
                builder.dedent();
            }
            FunctionKind::PartialEq => builder.line(&format!(
                "let equal (a : t) (b : t) : bool = {} (Ctypes.addr a) (Ctypes.addr b)",
                raw
            )),
            FunctionKind::Hash => builder.line(&format!(
                "let hash (t : t) : int = Unsigned.UInt64.to_int ({} (Ctypes.addr t))",
                raw
            )),
            FunctionKind::DebugToString => {
                emit_az_string_decoder(
                    builder,
                    ir,
                    "to_string (t : t)",
                    &format!("{} (Ctypes.addr t)", raw),
                );
            }
            _ => {}
        }
    }
    emit_variant_constructors(builder, ir, class, &mut taken, records);
    emit_class_entry_points(builder, ir, class, &mut taken);
    builder.dedent();
    builder.line("end");
    builder.blank();
}

/// The class's OWN api.json entry points - its constructors, static
/// methods and instance methods.
///
/// A tagged union is an api.json CLASS like any other, and the biggest
/// ones are mostly class API rather than variants: `CssProperty` declares
/// 229 constructors (`CssProperty.text_color(StyleTextColor)`) and three
/// methods (`value`, `format_css`, `is_initial`), `SvgPathElement`
/// fourteen methods, `Instant` and `Duration` their clocks. None of them
/// is a derive or a variant constructor, so before this the whole
/// `CssProperty` family was declared and reachable from nowhere.
///
/// Receiver: a `&self` / `&mut self` first argument becomes the module's
/// `t` and is passed as `Ctypes.addr t` (a by-value receiver, as
/// `AnimationTiming.evaluate` has, is passed as the value); an entry
/// point without one takes no `t`.
///
/// Values stay RAW here. This layer sits below `azul_managed` and the
/// class modules (OCaml compilation units cannot be mutually recursive),
/// and the finalised records only take part where they are named
/// explicitly (`emit_variant_constructors`): a returned wrapped struct
/// comes back as its `Ctypes.structure` rather than a finalised record,
/// and an argument the class layer would take as an OCaml `string` is the
/// raw `az_string`. The caller therefore owns anything returned: free it
/// through that type's own `delete`.
fn emit_class_entry_points(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    class_name: &str,
    taken: &mut BTreeSet<String>,
) {
    let mut first = true;
    for f in ir.functions_for_class(class_name).filter(|f| {
        matches!(
            f.kind,
            FunctionKind::Constructor
                | FunctionKind::StaticMethod
                | FunctionKind::Method
                | FunctionKind::MethodMut
        )
    }) {
        if first {
            builder.line("(* The class's own api.json entry points. Values are raw: this *)");
            builder.line("(* layer is below the records, so nothing returned is finalised. *)");
            first = false;
        }
        let mut name = idiomatic_method_name(&f.method_name);
        while !taken.insert(name.clone()) {
            name.push_str("_fn");
        }
        let receiver = f.args.first().is_some_and(|a| f.is_receiver_arg(a));
        let mut params: Vec<String> = Vec::new();
        let mut applied: Vec<String> = Vec::new();
        for (i, a) in f.args.iter().enumerate() {
            if i == 0 && receiver {
                params.push("(t : t)".to_string());
                applied.push(match a.ref_kind {
                    // The union crosses by value; every other receiver
                    // spelling is a pointer to the caller's bytes.
                    ArgRefKind::Owned => "t".to_string(),
                    _ => "(Ctypes.addr t)".to_string(),
                });
            } else {
                params.push(format!("p{}", i));
                applied.push(format!("p{}", i));
            }
        }
        if params.is_empty() {
            params.push("()".to_string());
            applied.push("()".to_string());
        }
        builder.line(&format!(
            "let {} {} = {} {}",
            name,
            params.join(" "),
            ocaml_binding_name(&f.c_name),
            applied.join(" ")
        ));
    }
}

/// The api.json constants of one module, as `module <Class>Constants`.
///
/// api.json declares them on a class (`GlContextPtr_ACCUM_ALPHA_BITS`), and
/// that class already has a module in the api layer, so the constants get
/// their own `<Class>Constants` module rather than shadowing it through the
/// facade's includes.
///
/// An OCaml value must start lowercase, so the C spelling is lowercased
/// whole (`ACCUM_ALPHA_BITS` -> `accum_alpha_bits`), and the four names
/// that land on an OCaml keyword (`true`, `false`, `and`, `or`) get the
/// usual trailing underscore.
///
/// The value is typed as the api.json type says, not as a plain `int`, so
/// a constant can be passed straight to the entry point it belongs to:
/// `Gl.enable (GlContextPtrConstants.blend)` needs an `Unsigned.UInt32.t`,
/// and an `int` there would not compile.
pub fn emit_constants_for(builder: &mut CodeBuilder, ir: &CodegenIR, api_module: &str) {
    let mut by_class: BTreeMap<&str, Vec<&ConstantDef>> = BTreeMap::new();
    for c in ir.constants.iter().filter(|c| c.module == api_module) {
        if let Some((class, _)) = c.name.split_once('_') {
            by_class.entry(class).or_default().push(c);
        }
    }
    for (class, consts) in by_class {
        builder.line(&format!(
            "(* The `{}` constants of api.json, typed as api.json types them. *)",
            class
        ));
        builder.line(&format!(
            "module {}Constants = struct",
            ocaml_module_name(class)
        ));
        builder.indent();
        for c in consts {
            let Some((_, bare)) = c.name.split_once('_') else {
                continue;
            };
            let name = sanitize_identifier(&bare.to_ascii_lowercase());
            let (ocaml_type, expr) = constant_value(&c.type_name, c.value.trim());
            builder.line(&format!("let {} : {} = {}", name, ocaml_type, expr));
        }
        builder.dedent();
        builder.line("end");
        builder.blank();
    }
}

/// `(OCaml type, expression)` of one constant.
///
/// The unsigned widths are `Unsigned.*` values, the same views the FFI
/// signatures use for `u8` / `u32` / `u64`, so a constant goes straight
/// into the call it belongs to.
///
/// The literal keeps api.json's own spelling (`0x0D5B` is a valid OCaml
/// int literal, and hex is how the GL documentation writes these) as long
/// as it fits OCaml's 63-bit `int`. The one that does not - the all-ones
/// `u64` - goes through `of_int64` on a hex literal, which OCaml accepts
/// for the whole 64-bit range (it wraps to `-1L` and `of_int64` reads the
/// bits back unsigned). `Int64.of_string` on the DECIMAL form would raise:
/// 18446744073709551615 is out of `int64` range.
fn constant_value(type_name: &str, value: &str) -> (String, String) {
    let as_u64 = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        .or_else(|| value.parse::<u64>().ok());
    let fits_ocaml_int = as_u64.is_some_and(|v| v <= i64::MAX as u64 / 2);
    let unsigned = |width: &str| {
        let module = format!("Unsigned.{}", width);
        let expr = match (fits_ocaml_int, as_u64) {
            (true, _) => format!("{}.of_int {}", module, value),
            (false, Some(v)) => format!("{}.of_int64 0x{:X}L", module, v),
            (false, None) => format!("{}.of_string \"{}\"", module, value),
        };
        (format!("{}.t", module), expr)
    };
    match type_name.trim() {
        "u8" => unsigned("UInt8"),
        "u16" => unsigned("UInt16"),
        "u32" => unsigned("UInt32"),
        "u64" => unsigned("UInt64"),
        "usize" => unsigned("Size_t"),
        "i64" | "isize" => ("int64".to_string(), format!("{}L", value)),
        "i32" => ("int32".to_string(), format!("{}l", value)),
        "f32" | "f64" => ("float".to_string(), value.to_string()),
        "bool" => ("bool".to_string(), value.to_string()),
        // Anything else api.json may grow: an OCaml int, which every
        // remaining integer type of the IR fits into on a 64-bit host.
        _ => ("int".to_string(), value.to_string()),
    }
}

/// The OCaml value name each derive capability is emitted under inside an
/// enum module. ONE table: the emitter above writes the value, the variant
/// constructors below read it to see which names are already taken (OCaml's
/// last `let` wins, so an unnoticed clash would delete a capability from the
/// module rather than fail the build).
fn derive_value_name(kind: FunctionKind) -> Option<&'static str> {
    // Keyed by IR FunctionKind; nothing here reads an api.json name.
    Some(match kind {
        FunctionKind::Default => "default",
        FunctionKind::DeepCopy => "clone",
        FunctionKind::PartialCmp => "partial_compare",
        FunctionKind::Cmp => "compare",
        FunctionKind::PartialEq => "equal",
        FunctionKind::Hash => "hash",
        // allow-api-name: our own `to_string`, keyed by IR FunctionKind.
        FunctionKind::DebugToString => "to_string",
        FunctionKind::Delete => "delete",
        _ => return None,
    })
}

/// `let delete t = Az<T>_delete (addr t)`.
///
/// A tagged union crosses the FFI as a bare `Ctypes.structure`, not as a
/// wrapper record, so no `Gc.finalise` is armed for it and this is the only
/// thing that ever frees what it owns. Call it exactly once, and never on a
/// value already handed to a C entry point by value - that call took
/// ownership of the bytes.
fn emit_union_free(builder: &mut CodeBuilder, raw: &str) {
    builder.line("(* Frees what this value owns - no finaliser is armed for a raw union. *)");
    builder.line(&format!("let delete (t : t) : unit = {} (Ctypes.addr t)", raw));
}

/// The variant constructors of a tagged union, as module values:
/// `let exact p0 = azStyleTextColorValue_exact p0`, `let auto () =
/// azStyleTextColorValue_auto ()`.
///
/// Without these a union can only be built by writing its tag byte by hand,
/// which is why `CssProperty`, `NodeType` and every `Option*` / `Result*`
/// were constructible from C and from no other binding surface.
///
/// Each constructor MOVES its payload into the union (the C entry point
/// takes it by value), so the payload must not be freed or reused after the
/// call; `delete` on the union releases the whole thing. A payload that is a
/// wrapped struct goes in as its record (`records`, the layer below this
/// one): the constructor passes `.raw` and marks the record disposed, so
/// its finaliser cannot free the moved bytes a second time:
///
/// ```text
/// let small_button (p0 : ribbon_button) =
///     let __ret = azRibbonItem_smallButton p0.raw in
///     p0.disposed <- true;
///     __ret
/// ```
///
/// The other parameters carry no type annotation on purpose: the `foreign`
/// value they are applied to fixes every type, and this layer has no `.mli`
/// that a hand-written annotation would have to match.
fn emit_variant_constructors(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    class_name: &str,
    taken: &mut BTreeSet<String>,
    records: &BTreeSet<&str>,
) {
    let mut first = true;
    for f in ir
        .functions_for_class(class_name)
        .filter(|f| f.kind == FunctionKind::EnumVariantConstructor)
    {
        if first {
            builder.line("(* Variant constructors. Each MOVES its payload into the union. *)");
            first = false;
        }
        let mut name = sanitize_identifier(&to_snake_case(&f.method_name));
        while !taken.insert(name.clone()) {
            name.push_str("_variant");
        }
        let mut params: Vec<String> = Vec::new();
        let mut applied: Vec<String> = Vec::new();
        let mut consumed: Vec<String> = Vec::new();
        for (i, a) in f.args.iter().enumerate() {
            let id = format!("p{}", i);
            let t = a.type_name.trim();
            if matches!(a.ref_kind, ArgRefKind::Owned) && records.contains(t) {
                params.push(format!("({} : {})", id, ocaml_wrapper_type_name(t)));
                applied.push(format!("{}.raw", id));
                consumed.push(id);
            } else {
                params.push(id.clone());
                applied.push(id);
            }
        }
        let binding = ocaml_binding_name(&f.c_name);
        if consumed.is_empty() {
            let args = if params.is_empty() {
                "()".to_string()
            } else {
                params.join(" ")
            };
            builder.line(&format!("let {} {} = {} {}", name, args, binding, args));
            continue;
        }
        builder.line(&format!("let {} {} =", name, params.join(" ")));
        builder.indent();
        builder.line(&format!(
            "let __ret = {} {} in",
            binding,
            applied.join(" ")
        ));
        for c in &consumed {
            builder.line(&format!("{}.disposed <- true;", c));
        }
        builder.line("__ret");
        builder.dedent();
    }
}

/// `let <header> : string = <decode the AzString the expression returns>`.
/// The AzString is returned by value and owns its heap buffer; nothing else
/// frees it, so it is deleted here once the bytes are copied out.
fn emit_az_string_decoder(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    header: &str,
    az_string_expr: &str,
) {
    let del = string_delete_binding(ir).unwrap_or_default();
    builder.line(&format!("let {} : string =", header));
    builder.indent();
    builder.line(&format!("let __s = {} in", az_string_expr));
    builder.line("let vec = Ctypes.getf __s az_string_field_vec in");
    builder.line("let vec_ptr = Ctypes.getf vec az_u8_vec_field_ptr in");
    builder.line("let vec_len = Unsigned.Size_t.to_int (Ctypes.getf vec az_u8_vec_field_len) in");
    builder.line(
        "let __out = if Ctypes.is_null vec_ptr || vec_len = 0 then \"\" else \
         Ctypes.string_from_ptr (Ctypes.from_voidp Ctypes.char vec_ptr) ~length:vec_len in",
    );
    builder.line(&format!("{} (Ctypes.addr __s);", del));
    builder.line("__out");
    builder.dedent();
}

/// A unit-only enum's module: the ADT (`type t = | A | B`), `to_int` /
/// `of_int` pinning the C ABI numbering, and its derive capabilities, all
/// typed on `t`.
///
/// `type az_x = int` is the FFI view (types.rs); the entry points take
/// `ptr az_x`, so the capabilities `Ctypes.allocate` a cell holding
/// `to_int x` — an int is not addressable.
fn emit_unit_enum_module(builder: &mut CodeBuilder, e: &EnumDef, ir: &CodegenIR) {
    let module = ocaml_module_name(&e.name);
    let ffi = ocaml_ffi_type_name(&e.name);
    let variant = |v: &str| sanitize_identifier(&super::to_pascal_case(v));
    let cell = |x: &str| format!("(Ctypes.allocate {} (to_int {}))", ffi, x);

    for d in &e.doc {
        builder.line(&format!("(* {} *)", sanitize_doc(d)));
    }
    builder.line(&format!("module {} = struct", module));
    builder.indent();
    builder.line("type t =");
    builder.indent();
    for v in &e.variants {
        builder.line(&format!("| {}", variant(&v.name)));
    }
    builder.dedent();
    builder.line("let to_int (x : t) : int =");
    builder.indent();
    builder.line("match x with");
    for (idx, v) in e.variants.iter().enumerate() {
        builder.line(&format!("| {} -> {}", variant(&v.name), idx));
    }
    builder.dedent();
    builder.line("let of_int (x : int) : t option =");
    builder.indent();
    builder.line("match x with");
    for (idx, v) in e.variants.iter().enumerate() {
        builder.line(&format!("| {} -> Some {}", idx, variant(&v.name)));
    }
    builder.line("| _ -> None");
    builder.dedent();

    // The enum a callback answers with (`Update`): run a body in which a
    // missing value (`None`, from a `let*` chain) or an error (`Error _`,
    // written to stderr) means "nothing to do" - the first variant, which is
    // what the engine answers for a skipped callback.
    if ir.callback_return_unit_enums().iter().any(|c| c.name == e.name) {
        if let Some(first) = e.variants.first() {
            let fallback = variant(&first.name);
            let name = format!("or_{}", to_snake_case(&first.name));
            builder.line(&format!(
                "let {} (f : unit -> t option) : t = match f () with Some u -> u | None -> {}",
                name, fallback
            ));
            builder.line(&format!(
                "let {}_on_error (f : unit -> (t, 'e) result) : t = match f () with Ok u -> u | \
                 Error _ -> prerr_endline \"azul: a callback failed\"; {}",
                name, fallback
            ));
        }
    }

    let mut seen: Vec<FunctionKind> = Vec::new();
    for f in ir.functions_for_class(&e.name) {
        if !matches!(
            f.kind,
            FunctionKind::PartialEq
                | FunctionKind::Hash
                | FunctionKind::DebugToString
                | FunctionKind::Cmp
                | FunctionKind::PartialCmp
                | FunctionKind::Default
        ) || seen.contains(&f.kind)
        {
            continue;
        }
        seen.push(f.kind);
        let raw = ocaml_binding_name(&f.c_name);
        match f.kind {
            FunctionKind::PartialEq => builder.line(&format!(
                "let equal (a : t) (b : t) : bool = {} {} {}",
                raw,
                cell("a"),
                cell("b")
            )),
            FunctionKind::Hash => builder.line(&format!(
                "let hash (x : t) : int = Unsigned.UInt64.to_int ({} {})",
                raw,
                cell("x")
            )),
            FunctionKind::DebugToString => {
                emit_az_string_decoder(builder, ir, "to_string (x : t)", &format!("{} {}", raw, cell("x")));
            }
            FunctionKind::Cmp => {
                builder.line("let compare (a : t) (b : t) : int =");
                builder.indent();
                builder.line(&format!(
                    "match Unsigned.UInt8.to_int ({} {} {}) with",
                    raw,
                    cell("a"),
                    cell("b")
                ));
                builder.line("| 0 -> -1");
                builder.line("| 1 -> 0");
                builder.line("| _ -> 1");
                builder.dedent();
            }
            FunctionKind::PartialCmp => {
                builder.line("let partial_compare (a : t) (b : t) : int option =");
                builder.indent();
                builder.line(&format!(
                    "match Unsigned.UInt8.to_int ({} {} {}) with",
                    raw,
                    cell("a"),
                    cell("b")
                ));
                builder.line("| 0 -> Some (-1)");
                builder.line("| 1 -> Some 0");
                builder.line("| 2 -> Some 1");
                builder.line("| _ -> None");
                builder.dedent();
            }
            FunctionKind::Default => builder.line(&format!(
                "let default () : t = match of_int ({} ()) with | Some x -> x | None -> failwith \
                 \"invalid {} discriminant\"",
                raw, module
            )),
            _ => {}
        }
    }

    builder.dedent();
    builder.line("end");
    builder.blank();
}

/// Does this class get a module-level `compare`?
///
/// Shared by the `.ml` and the `.mli` on purpose: the two drifting is exactly
/// how OCaml came to define `equal`/`hash`/`to_string` that no consumer could
/// reach.
fn ocaml_has_compare(s: &StructDef, ir: &CodegenIR) -> bool {
    let sym = format!("Az{}_cmp", s.name);
    (s.traits.is_ord || s.traits.is_partial_ord) && ir.has_function(&sym)
}

/// `compare` routed through `Az<X>_cmp`.
///
/// The C ABI answers 0 = Less, 1 = Equal, 2 = Greater; OCaml's `compare`
/// wants negative / zero / positive. The two encodings are both total orders
/// over the same three outcomes, so the mapping is exact rather than invented:
/// 0 -> -1, 1 -> 0, 2 -> 1.
fn emit_ocaml_compare_if_supported(
    builder: &mut CodeBuilder,
    s: &StructDef,
    ir: &CodegenIR,
    has_wrapper: bool,
) {
    if !ocaml_has_compare(s, ir) {
        return;
    }
    let sym = format!("Az{}_cmp", s.name);
    let raw = ocaml_binding_name(&sym);
    let self_a = if has_wrapper { "a.raw" } else { "a" };
    let self_b = if has_wrapper { "b.raw" } else { "b" };
    builder.line(&format!("(* Total order routed through {}. *)", sym));
    builder.line("let compare (a : t) (b : t) : int =");
    builder.indent();
    builder.line(&format!(
        "match Unsigned.UInt8.to_int ({} (Ctypes.addr {}) (Ctypes.addr {})) with",
        raw, self_a, self_b
    ));
    builder.line("| 0 -> -1");
    builder.line("| 1 -> 0");
    builder.line("| _ -> 1");
    builder.dedent();
    builder.blank();
}

/// Does this class get a module-level `equal`? Shared by both emitters.
fn ocaml_has_equal(s: &StructDef, ir: &CodegenIR) -> bool {
    let sym = format!("Az{}_partialEq", s.name);
    s.traits.is_partial_eq && ir.has_function(&sym)
}

/// Does this class get a module-level `hash`? Shared by both emitters.
fn ocaml_has_hash(s: &StructDef, ir: &CodegenIR) -> bool {
    let sym = format!("Az{}_hash", s.name);
    s.traits.is_hash && ir.has_function(&sym)
}

/// The name this class's `_toDbgString` is emitted under, or `None` when
/// the class does not export one.
///
/// Normally `to_string`. Three classes already own that name with a
/// DIFFERENT function - `Json.to_string` and `Url.to_string` are api.json
/// methods that serialise, and the `String` wrapper decodes its own bytes -
/// and Rust's `Debug` rendering is not the same value, so it is a second
/// accessor rather than a duplicate: it takes `debug_string`, which is what
/// Ruby (`inspect`), Node / C# (`toDebugString`) and Kotlin (`debugString`)
/// each did with the same clash.
///
/// One function, two callers: the `.mli` writes the `val` and the `.ml` the
/// `let` from this same answer, so the interface can never name something
/// the implementation did not define.
fn ocaml_debug_string_name(s: &StructDef, ir: &CodegenIR) -> Option<&'static str> {
    let sym = format!("Az{}_toDbgString", s.name);
    if !(s.traits.is_debug && ir.has_function(&sym)) {
        return None;
    }
    // The string type decodes its own bytes under `to_string` (a wrapper
    // method, not an api.json one), so the name is taken there too.
    let own_surface = |name: &str| {
        // allow-api-name: the string type's own decoder owns `to_string`.
        (matches!(s.category, TypeCategory::String) && name == "to_string")
            || ir
                .functions
                .iter()
                // Compared against the OCaml name this emitter is about to
                // define, after `idiomatic_method_name` mapped the api.json
                // one onto it: a collision check, not a behaviour switch.
                .any(|f| f.class_name == s.name && idiomatic_method_name(&f.method_name) == name)
    };
    // The OCaml names this emitter may define, in order of preference; the
    // find below asks whether the CLASS already took one.
    // allow-api-name: these three are our names, not api.json's.
    ["to_string", "debug_string", "to_dbg_string"]
        .into_iter()
        .find(|candidate| !own_surface(candidate))
}

/// Does this class get `partial_compare`? Only when it exports `_partialCmp`
/// and NOT `_cmp` - a type with a total order already has `compare`, which is
/// the stronger and more idiomatic surface.
fn ocaml_has_partial_compare(s: &StructDef, ir: &CodegenIR) -> bool {
    if ocaml_has_compare(s, ir) {
        return false;
    }
    let sym = format!("Az{}_partialCmp", s.name);
    s.traits.is_partial_ord && ir.has_function(&sym)
}

/// `partial_compare` routed through `Az<X>_partialCmp`.
///
/// Deliberately NOT spelled `compare`. The ABI answers 255 for "incomparable"
/// (`None` on the Rust side) and OCaml's `compare : t -> t -> int` has no
/// honest value for that - any int it returned would assert an ordering the
/// type does not have. `int option` says exactly what PartialOrd means.
fn emit_ocaml_partial_compare_if_supported(
    builder: &mut CodeBuilder,
    s: &StructDef,
    ir: &CodegenIR,
    has_wrapper: bool,
) {
    if !ocaml_has_partial_compare(s, ir) {
        return;
    }
    let sym = format!("Az{}_partialCmp", s.name);
    let raw = ocaml_binding_name(&sym);
    let a = if has_wrapper { "a.raw" } else { "a" };
    let b = if has_wrapper { "b.raw" } else { "b" };
    builder.line(&format!("(* Partial order routed through {}. *)", sym));
    builder.line("let partial_compare (a : t) (b : t) : int option =");
    builder.indent();
    builder.line(&format!(
        "match Unsigned.UInt8.to_int ({} (Ctypes.addr {}) (Ctypes.addr {})) with",
        raw, a, b
    ));
    builder.line("| 0 -> Some (-1)");
    builder.line("| 1 -> Some 0");
    builder.line("| 2 -> Some 1");
    builder.line("| _ -> None");
    builder.dedent();
    builder.blank();
}
