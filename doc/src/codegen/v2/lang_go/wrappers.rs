//! Idiomatic Go wrapper-type emission for the Go (purego) generator.
//!
//! For every IR struct we emit a wrapper around the Go-native mirror
//! type from `types.go`:
//!
//! ```go
//! type App struct {
//!     inner *AzApp            // Go-heap allocated; nil once closed
//! }
//!
//! func NewApp(data AzRefAny, config AzAppConfig) *App {
//!     v := AzApp_create(data, config)   // raw layer, functions*.go
//!     self := &App{ inner: &v }
//!     runtime.SetFinalizer(self, func(x *App) { x.Close() })
//!     return self
//! }
//!
//! func (self *App) Run(options AzWindowCreateOptions) {
//!     AzApp_run(self.inner, options)
//! }
//!
//! // Close implements io.Closer. It's safe to call more than once.
//! func (self *App) Close() error { ... AzApp_delete(self.inner) ... }
//! ```
//!
//! Conventions:
//!
//! * The wrapper struct uses the **unprefixed** type name (`App`); the raw
//!   Go-native type is `AzApp` and the raw call is `AzApp_create`.
//! * Types with an `Az<T>_delete` hold `inner *AzT` on the Go heap and
//!   implement `io.Closer`; a `runtime.SetFinalizer` safety net runs the
//!   destructor on GC if `Close()` was forgotten and is cleared inside
//!   `Close()` so it never runs twice. Types without a destructor hold
//!   `inner AzT` by value.
//! * Constructors / static factories become `New<Type>[<Method>](...)`.
//! * Instance methods take a `*Self` receiver and pass `self.inner`
//!   (pointer) or `*self.inner` (by-value self, which consumes the
//!   wrapper) to the raw layer.
//! * Aggregate parameters and returns are the Go-native `Az*` types, so a
//!   consumer package can name every type in every signature.
//! * A method that returns a plain value type with a wrapper (no destructor)
//!   returns that wrapper, so its methods can be called on the result
//!   (`info.GetBounds().GetPhysicalSize()`) and it fits where the API takes
//!   the wrapper.
//! * A field that holds a callback, or an Option of one, has a setter that
//!   takes a Go function (`opts.SetCreateCallback(azul.Bind(f))`).
//! * A parameter that takes the core form of a callback (`ImageRefCallback`)
//!   is `any`: a Go function, a wrapper or the raw struct. A parameter that
//!   takes a borrowed read-only slice (`U8VecRef`, `TessellatedSvgNodeVecRef`)
//!   is `any`: a Go slice of the items, a wrapper or the raw struct. Both
//!   are converted by the `azGo<Type>Arg` functions of `callbacks.go`.
//! * `<Vec>FromList` of a Vec of a tagged union takes the native values.
//!
//! Every native call goes through the raw layer in `functions.go`; this
//! file contains no purego of its own.
//!
//! # Skipped categories
//!
//! * `TypeCategory::Recursive`, `VecRef`, `Boxed`, `GenericTemplate`,
//!   `DestructorOrClone`, `CallbackTypedef` — unless the class declares
//!   capabilities (`_partialEq`, `_toDbgString`, ...), which take pointers
//!   and are always safe to wrap.

use anyhow::Result;

use super::super::config::CodegenConfig;
use super::super::field_access::owning_record_fields;
use super::super::generator::CodeBuilder;
use super::super::ir::{ArgRefKind, CodegenIR, FunctionDef, FunctionKind, StructDef, TypeCategory};
use super::types::{go_pointer_to, go_value_type};
use super::super::managed_host_invoker::{
    callback_field_info, core_callback_arg, host_invoker_kinds, layout_callback_factory_info,
    read_slice_element, to_snake_case, wrapper_name, CallbackFieldInfo, LayoutCallbackFactoryInfo,
};
use super::super::managed_lang_helpers::{is_refany_type, vec_list_or_union, VecItems};
use super::{ffi_type_name, idiomatic_method_name, sanitize_identifier, snake_to_pascal};

/// Generate the contents of `wrappers.go`.
pub fn generate(ir: &CodegenIR, config: &CodegenConfig) -> Result<String> {
    let mut b = CodeBuilder::new(&config.indent);

    emit_header(&mut b);

    for s in &ir.structs {
        if !should_emit_wrapper(s, ir, config) {
            continue;
        }
        emit_struct_wrapper(&mut b, s, ir, config);
    }

    emit_enum_trait_methods(&mut b, ir, config);
    emit_optional_helpers(&mut b, ir, config);

    Ok(b.finish())
}

// ============================================================================
// Options and Results: nil-able pointers in, (T, bool) / (T, error) out
// ============================================================================

/// How the value inside an Option or a Result crosses the Go surface.
#[derive(Clone)]
enum GoPayload {
    /// A wrapper (`FilePath`): `*FilePath` both ways, moved in with `Raw()`.
    Wrapper { go: String, owns: bool },
    /// A plain Go value (`AzColorU`, `uint32`): `*V` in (nil is None), `V` out.
    Value(String),
}

impl GoPayload {
    /// The type a parameter takes (nil is None).
    fn param(&self) -> String {
        match self {
            GoPayload::Wrapper { go, .. } => format!("*{}", go),
            GoPayload::Value(v) => format!("*{}", v),
        }
    }

    /// The type a return value gives.
    fn result(&self) -> String {
        match self {
            GoPayload::Wrapper { go, .. } => format!("*{}", go),
            GoPayload::Value(v) => v.clone(),
        }
    }

    /// The raw value of a non-nil parameter `v`.
    fn raw_of(&self, v: &str) -> String {
        match self {
            GoPayload::Wrapper { .. } => format!("{}.Raw()", v),
            GoPayload::Value(_) => format!("*{}", v),
        }
    }

    /// Lines turning the raw payload behind pointer `p` into `out`, which
    /// takes the payload over.
    fn own(&self, p: &str, out: &str) -> Vec<String> {
        match self {
            GoPayload::Wrapper { go, owns: true } => vec![
                format!("{out}_val := *{p}"),
                format!("{out} := &{go}{{ inner: &{out}_val }}"),
                format!("runtime.SetFinalizer({out}, func(x *{go}) {{ x.Close() }})"),
            ],
            GoPayload::Wrapper { go, owns: false } => vec![format!("{out} := &{go}{{ inner: *{p} }}")],
            GoPayload::Value(_) => vec![format!("{out} := *{p}")],
        }
    }
}

fn go_payload(t: &str, ir: &CodegenIR, config: &CodegenConfig) -> Option<GoPayload> {
    let t = t.trim();
    if is_refany_type(t, ir) || super::super::lang_csharp::wrappers::field_type_carries_callback(t, ir) {
        return None;
    }
    if let Some(st) = ir.find_struct(t) {
        if should_emit_wrapper(st, ir, config) {
            return Some(GoPayload::Wrapper {
                go: sanitize_identifier(t),
                owns: has_destructor(t, ir),
            });
        }
    }
    if let Some(p) = super::primitive_to_go(t) {
        if p.is_empty() {
            return None;
        }
        return Some(GoPayload::Value(p.to_string()));
    }
    Some(GoPayload::Value(go_value_type(t, ir)))
}

/// An Option mirror the surface shows as a nil-able pointer / `(T, bool)`.
fn go_option(t: &str, ir: &CodegenIR, config: &CodegenConfig) -> Option<GoPayload> {
    let t = t.trim();
    let payload = ir.option_payload(t)?;
    if !config.should_include_type(t)
        || super::super::lang_csharp::wrappers::field_type_carries_callback(t, ir)
    {
        return None;
    }
    go_payload(payload, ir, config)
}

/// A Result mirror the surface shows as `(T, error)`: the Ok payload (None
/// for a unit Ok) and the Err payload.
fn go_result(t: &str, ir: &CodegenIR, config: &CodegenConfig) -> Option<(Option<GoPayload>, GoPayload)> {
    let t = t.trim();
    let (ok, err) = ir.result_payloads(t)?;
    if !config.should_include_type(t) {
        return None;
    }
    let ok = match ok {
        Some(o) => Some(go_payload(o, ir, config)?),
        None => None,
    };
    Some((ok, go_payload(err?, ir, config)?))
}

/// The Go return type and the helper that converts a call's raw Option /
/// Result: `(*FileOpenResult, bool)` + `azOptTakeOptionFileOpenResult`.
fn go_optional_return(rt: &str, ir: &CodegenIR, config: &CodegenConfig) -> Option<(String, String)> {
    let rt = rt.trim();
    if let Some(p) = go_option(rt, ir, config) {
        return Some((format!("({}, bool)", p.result()), format!("azOptTake{}", rt)));
    }
    if let Some((ok, _)) = go_result(rt, ir, config) {
        let ty = match ok {
            Some(o) => format!("({}, error)", o.result()),
            None => "error".to_string(),
        };
        return Some((ty, format!("azResTake{}", rt)));
    }
    None
}

/// The callback kind of an owned callback-wrapper argument whose kind has a
/// Go registration: such a parameter takes `any` (a Go function, the wrapper
/// or the raw struct; see `azGo<Kind>Arg`).
fn host_callback_arg(a: &super::super::ir::FunctionArg, ir: &CodegenIR) -> Option<String> {
    let ci = a.callback_info.as_ref()?;
    if a.ref_kind != ArgRefKind::Owned || ci.callback_wrapper_name != a.type_name.trim() {
        return None;
    }
    host_invoker_kinds(ir)
        .any(|cb| wrapper_name(cb) == ci.callback_wrapper_name)
        .then(|| ci.callback_wrapper_name.clone())
}

/// The items of a read-only slice type (`U8VecRef`, `TessellatedSvgNodeVecRef`) as Go spells them.
pub(crate) enum GoSliceItems {
    /// A number: the Go slice's own memory is lent for the call.
    Prim(String),
    /// A wrapper: the raw values of the wrappers are copied into one contiguous array for the call.
    Wrapper { go: String, ffi: String, owning: bool },
}

/// The Go items of slice type `type_name`, or `None` when it is no read-only slice or its items
/// have no Go spelling.
pub(crate) fn go_slice_items(
    type_name: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Option<GoSliceItems> {
    let element = read_slice_element(ir, type_name)?;
    if let Some(p) = super::primitive_to_go(&element) {
        return (!p.is_empty()).then(|| GoSliceItems::Prim(p.to_string()));
    }
    let s = ir.find_struct(&element)?;
    should_emit_wrapper(s, ir, config).then(|| GoSliceItems::Wrapper {
        go: sanitize_identifier(&element),
        ffi: ffi_type_name(&element),
        owning: has_destructor(&element, ir),
    })
}

/// The items of an argument that takes a Go slice: an owned read-only slice, which the engine
/// only borrows for the call.
fn go_slice_arg(
    a: &super::super::ir::FunctionArg,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Option<GoSliceItems> {
    if a.ref_kind != ArgRefKind::Owned {
        return None;
    }
    go_slice_items(&a.type_name, ir, config)
}

fn emit_optional_helpers(b: &mut CodeBuilder, ir: &CodegenIR, config: &CodegenConfig) {
    b.line("// AzulError is the error of a call whose Result was Err: Value holds the");
    b.line("// API's error value (a wrapper or a plain value).");
    b.line("type AzulError struct {");
    b.line("    Value any");
    b.line("}");
    b.blank();
    b.line("func (e *AzulError) Error() string {");
    b.line("    return fmt.Sprint(e.Value)");
    b.line("}");
    b.blank();
    for e in &ir.enums {
        let name = &e.name;
        let ffi = ffi_type_name(name);
        if let Some(p) = go_option(name, ir, config) {
            b.line(&format!(
                "// azOptIn{name} is the {ffi} for a parameter: nil is None, anything else is moved in."
            ));
            b.line(&format!("func azOptIn{name}(v {}) {ffi} {{", p.param()));
            b.line("    if v == nil {");
            b.line(&format!("        return {ffi}_None()"));
            b.line("    }");
            b.line(&format!("    return {ffi}_Some({})", p.raw_of("v")));
            b.line("}");
            b.blank();
            b.line(&format!(
                "// azOptTake{name} takes a {ffi} apart: its payload moves into the result."
            ));
            b.line(&format!("func azOptTake{name}(o {ffi}) ({}, bool) {{", p.result()));
            b.line("    p := o.AsSome()");
            b.line("    if p == nil {");
            b.line(&format!("        var zero {}", p.result()));
            b.line("        return zero, false");
            b.line("    }");
            for l in p.own("p", "ret") {
                b.line(&format!("    {}", l));
            }
            b.line("    return ret, true");
            b.line("}");
            b.blank();
        } else if let Some((ok, err)) = go_result(name, ir, config) {
            let ret = match &ok {
                Some(o) => format!("({}, error)", o.result()),
                None => "error".to_string(),
            };
            b.line(&format!(
                "// azResTake{name} takes a {ffi} apart: Ok is the value, Err an *AzulError."
            ));
            b.line(&format!("func azResTake{name}(r {ffi}) {ret} {{"));
            b.line("    if e := r.AsErr(); e != nil {");
            for l in err.own("e", "errv") {
                b.line(&format!("        {}", l));
            }
            match &ok {
                Some(o) => {
                    b.line(&format!("        var zero {}", o.result()));
                    b.line("        return zero, &AzulError{ Value: errv }");
                }
                None => b.line("        return &AzulError{ Value: errv }"),
            }
            b.line("    }");
            match &ok {
                Some(o) => {
                    b.line("    p := r.AsOk()");
                    for l in o.own("p", "ret") {
                        b.line(&format!("    {}", l));
                    }
                    b.line("    return ret, nil");
                }
                None => b.line("    return nil"),
            }
            b.line("}");
            b.blank();
        }
    }
}

/// If a method/factory returns this (by-value, owned) type, report the Go
/// wrapper name to box it in, and whether the wrapper owns native memory.
///
/// An owning wrapper (the type has an `Az<T>_delete`) is boxed with a
/// `runtime.SetFinalizer` GC safety net armed, mirroring how self-returning
/// factories/methods are handled. A wrapper of a plain value type (no
/// destructor) holds the value itself and needs no finalizer; boxing it keeps
/// a returned value usable wherever the API takes that wrapper, which the
/// raw `Az*` struct is not.
///
/// Returns `None` (keep the raw `Az*` return) unless ALL hold:
///   * the return is a bare type name - pointers/refs (`*`, `&`) are
///     borrows the callee still owns, so we must never free them;
///   * the IR has a matching struct whose wrapper is actually emitted;
///   * the type is no Option / Result mirror, which has its own return form.
fn owned_wrapper_return(
    ret_ty: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Option<(String, bool)> {
    let t = ret_ty.trim();
    if t.starts_with('&') || t.starts_with('*') {
        return None;
    }
    let s = ir.find_struct(t)?;
    if !should_emit_wrapper(s, ir, config) {
        return None;
    }
    let owning = has_destructor(t, ir);
    if !owning && go_optional_return(t, ir, config).is_some() {
        return None;
    }
    Some((sanitize_identifier(t), owning))
}


fn borrowed_wrapper_return(ret_ty: &str, ir: &CodegenIR, config: &CodegenConfig) -> Option<(String, bool)> {
    let t = ret_ty.trim();
    let is_ptr = t.starts_with('&') || t.starts_with('*');
    if !is_ptr {
        return None;
    }
    let base = t.trim_start_matches("&mut ").trim_start_matches("*mut ")
                .trim_start_matches('&').trim_start_matches('*').trim();
    let s = ir.find_struct(base)?;
    if !should_emit_wrapper(s, ir, config) {
        return None;
    }
    let has_del = has_destructor(base, ir);
    Some((sanitize_identifier(base), has_del))
}

fn emit_header(b: &mut CodeBuilder) {
    b.line("// ============================================================================");
    b.line("// wrappers.go - Idiomatic Go wrappers (heap-owning types implementing io.Closer).");
    b.line("// Auto-generated by azul-doc codegen v2 (lang_go). DO NOT EDIT MANUALLY.");
    b.line("// ============================================================================");
    b.line("//");
    b.line("// Pair each `azul.NewFoo(...)` with `defer foo.Close()` for deterministic");
    b.line("// cleanup. A `runtime.SetFinalizer` safety net runs the destructor on GC");
    b.line("// if you forget; the finalizer is cleared inside `Close()` so the same");
    b.line("// destructor never executes twice. Methods/factories that RETURN an owned");
    b.line("// heap type are likewise returned as a `*Wrapper` with a finalizer armed.");
    b.line("// Every native call goes through the raw layer in functions.go (purego);");
    b.line("// this file binds nothing itself.");
    b.line("//");
    b.line("// Fields are getter / setter methods (`ws.Title()`, `ws.SetTitle(\"x\")`). A");
    b.line("// field holding another heap type is a borrowed view, so nested writes reach");
    b.line("// the owner (`opts.WindowState().SetTitle(\"x\")`); a value field is a copy:");
    b.line("//");
    b.line("//     size := opts.WindowState().Size()");
    b.line("//     size.Dimensions.Width, size.Dimensions.Height = 800, 600");
    b.line("//     opts.WindowState().SetSize(size)");
    b.blank();
    b.line("package azul");
    b.blank();
    // `unsafe` is needed by any signature carrying a raw pointer
    // (`unsafe.Pointer` args and returns such as `RefAny.GetDataPtr`);
    // `runtime` by the finalizer safety net. Both are blank-referenced
    // below so a package that happens to use neither still compiles.
    b.line("import (");
    b.line("    \"fmt\"");
    b.line("    \"runtime\"");
    b.line("    \"unsafe\"");
    b.line(")");
    b.blank();
    b.line("var _ = runtime.GC");
    b.line("var _ = unsafe.Sizeof(uintptr(0))");
    b.blank();
}

// ============================================================================
// Inclusion filters
// ============================================================================

pub(crate) fn should_emit_wrapper(s: &StructDef, ir: &CodegenIR, config: &CodegenConfig) -> bool {
    if !config.should_include_type(&s.name) {
        return false;
    }
    if !s.generic_params.is_empty() {
        return false;
    }
    match s.category {
        TypeCategory::Recursive
        | TypeCategory::VecRef
        | TypeCategory::Boxed
        | TypeCategory::GenericTemplate
        | TypeCategory::DestructorOrClone
        | TypeCategory::CallbackTypedef => {
            // ... unless the class declares capabilities. These exclusions are
            // about ORDINARY methods - a Boxed heap wrapper or a raw callback
            // typedef cannot be passed by value - and that reasoning does not
            // reach `Az{T}_partialEq(a, b) -> bool` or
            // `Az{T}_toDbgString(ptr) -> AzString`, which take pointers and
            // return scalars. Same carve-out the recursive types needed.
            if !has_declared_capability(&s.name, ir) {
                return false;
            }
        }
        _ => {}
    }
    true
}

/// Does this class declare capabilities the C ABI exports for it?
fn has_declared_capability(class_name: &str, ir: &CodegenIR) -> bool {
    ir.functions_for_class(class_name)
        .any(|f| f.kind.is_declared_capability())
}

pub(crate) fn has_destructor(class_name: &str, ir: &CodegenIR) -> bool {
    ir.functions_for_class(class_name)
        .any(|f| f.kind == FunctionKind::Delete)
}

/// Is `name` a top-level type name of the generated Go package?
///
/// `types.go` declares the bare name of every enum, type alias and callback
/// typedef, and of every struct (as an alias, or as the wrapper that
/// `wrappers.go` emits). `AzulError` comes from `emit_optional_helpers`.
fn is_emitted_type_name(name: &str, ir: &CodegenIR, config: &CodegenConfig) -> bool {
    if name == "AzulError" {
        return true;
    }
    ir.enums
        .iter()
        .any(|e| config.should_include_type(&e.name) && sanitize_identifier(&e.name) == name)
        || ir.structs
            .iter()
            .any(|s| config.should_include_type(&s.name) && sanitize_identifier(&s.name) == name)
        || ir.type_aliases
            .iter()
            .any(|t| config.should_include_type(&t.name) && sanitize_identifier(&t.name) == name)
        || ir.callback_typedefs
            .iter()
            .any(|c| config.should_include_type(&c.name) && sanitize_identifier(&c.name) == name)
}

// ============================================================================
// Wrapper struct emission
// ============================================================================

fn emit_struct_wrapper(b: &mut CodeBuilder, s: &StructDef, ir: &CodegenIR, config: &CodegenConfig) {
    let go_name = sanitize_identifier(&s.name);
    let ffi_name = ffi_type_name(&s.name);
    let has_delete = has_destructor(&s.name, ir);

    for d in &s.doc {
        b.line(&format!("// {}", d));
    }

    b.line(&format!("type {} struct {{", go_name));
    b.indent();
    if has_delete {
            b.line(&format!("inner *{}", ffi_name));
            // `inner` is a pointer, and two very different things hand one out:
            // a constructor, which allocates the value on the Go heap and owns
            // it, and a callback argument, which points into the invoker's
            // argument array and owns nothing. Without this flag `Close()`
            // could not tell them apart and ran the destructor on a value the
            // caller still owns.
            b.line("// borrowed marks an `inner` this wrapper does NOT own: a");
            b.line("// callback argument pointing into the caller's frame.");
            b.line("// Close() must not run the destructor on such a pointer.");
            b.line("borrowed bool");
    } else {
        b.line(&format!("inner {}", ffi_name));
    }
    b.dedent();
    b.line("}");
    b.blank();

    // Non-destructive access to the raw value (Raw() moves it out).
    b.line(&format!(
        "// Inner returns the wrapped {} without taking ownership: reads and",
        ffi_name
    ));
    b.line("// writes through the pointer reach this wrapper's value, which still");
    b.line("// owns (and frees) it. Raw() is the consuming counterpart.");
    if has_delete {
        b.line("// nil once the wrapper was closed or consumed.");
    }
    b.line(&format!("func (self *{}) Inner() *{} {{", go_name, ffi_name));
    b.line(if has_delete { "    return self.inner" } else { "    return &self.inner" });
    b.line("}");
    b.blank();

    // The IR builder rewrites the implicit `&self` argument to a name
    // that matches `to_snake_case(class_name)` (e.g. method on `App`
    // carries an arg named `app`). We strip it from the user-facing
    // signatures and rebind the receiver instead.
    let self_arg = to_snake_case(&s.name);

    // Constructors & static factories. The constructor that takes the
    // layout callback kind is emitted by managed.rs as the smart factory
    // `<Class>Create(fn <Kind>Func)` instead (same Go name).
    let factory = layout_callback_factory_info(s, ir);
    for f in ir.functions_for_class(&s.name) {
        if factory
            .as_ref()
            .is_some_and(|info| is_layout_factory_constructor(f, info))
        {
            continue;
        }
        match f.kind {
            FunctionKind::Constructor | FunctionKind::StaticMethod | FunctionKind::Default => {
                emit_static_factory(b, &go_name, f, &self_arg, ir, config, has_delete);
            }
            _ => {}
        }
    }

    emit_vec_from_list(b, s, &go_name, ir);

    emit_record_create(b, s, &go_name, ir, config);

    // Instance methods.
    for f in ir.functions_for_class(&s.name) {
        match f.kind {
            FunctionKind::Method | FunctionKind::MethodMut => {
                emit_instance_method(b, &go_name, f, &self_arg, ir, config, /* clone */ false);
            }
            FunctionKind::DeepCopy => {
                emit_instance_method(b, &go_name, f, &self_arg, ir, config, /* clone */ true);
            }
            _ => {}
        }
    }

    // Trait entry points.
    emit_trait_methods(b, &go_name, &s.name, ir);

    // The struct's fields as getter / setter methods.
    emit_field_accessors(b, s, &go_name, ir, config);

    // Destructor + io.Closer.
    if has_delete {
        b.line("// Close releases the underlying native resources. It implements io.Closer.");
        b.line("// Safe to call more than once; subsequent calls are no-ops. The matching");
        b.line(&format!(
            "// `runtime.SetFinalizer` registered by `New{}` is cleared so the",
            go_name
        ));
        b.line("// destructor never runs twice.");
        b.line(&format!("func (self *{}) Close() error {{", go_name));
        b.indent();
        b.line("if self == nil || self.inner == nil {");
        b.indent();
        b.line("return nil");
        b.dedent();
        b.line("}");
            b.line("if self.borrowed {");
            b.indent();
            b.line("// Someone else's value: drop our view of it and stop there.");
            b.line("self.inner = nil");
            b.line("runtime.SetFinalizer(self, nil)");
            b.line("return nil");
            b.dedent();
            b.line("}");
            b.line(&format!("{}_delete(self.inner)", ffi_name));
        b.line("self.inner = nil");
        b.line("runtime.SetFinalizer(self, nil)");
        b.line("return nil");
        b.dedent();
        b.line("}");
        b.blank();
    }
}

/// `<Vec>FromList(items)`: a Vec built from a Go slice. `copyFromPtr` clones the items, so the
/// caller keeps its own.
///
/// The items are Go `string`s, Go numbers, wrapper pointers or the native values of a tagged
/// union. A Vec of anything else has no list constructor.
fn emit_vec_from_list(b: &mut CodeBuilder, s: &StructDef, go_name: &str, ir: &CodegenIR) {
    let Some(list) = vec_list_or_union(s, ir) else {
        return;
    };
    let copy = format!("{}_copyFromPtr", ffi_type_name(&s.name));
    let wrap = |b: &mut CodeBuilder| {
        b.line(&format!("self := &{go_name}{{ inner: &self_val }}"));
        b.line(&format!("runtime.SetFinalizer(self, func(x *{go_name}) {{ x.Close() }})"));
        b.line("return self");
    };
    match &list.items {
        VecItems::Prim(p) => {
            let ty = match p.as_str() {
                "u8" => "uint8",
                "i8" => "int8",
                "u16" => "uint16",
                "i16" => "int16",
                "u32" => "uint32",
                "i32" => "int32",
                "u64" => "uint64",
                "i64" => "int64",
                "usize" => "uintptr",
                "f32" => "float32",
                "f64" => "float64",
                _ => return,
            };
            b.line(&format!(
                "// {go_name}FromList builds a `{}` from a slice (`copyFromPtr` copies the items).",
                s.name
            ));
            b.line(&format!("func {go_name}FromList(items []{ty}) *{go_name} {{"));
            b.indent();
            b.line(&format!("var first *{ty}"));
            b.line("if len(items) > 0 {");
            b.line("    first = &items[0]");
            b.line("}");
            b.line(&format!("self_val := {copy}(first, uintptr(len(items)))"));
            b.line("runtime.KeepAlive(items)");
            wrap(b);
            b.dedent();
            b.line("}");
            b.blank();
        }
        VecItems::Str => {
            b.line(&format!(
                "// {go_name}FromList builds a `{}` from Go strings (`copyFromPtr` clones them).",
                s.name
            ));
            b.line(&format!("func {go_name}FromList(items []string) *{go_name} {{"));
            b.indent();
            b.line("raw := make([]AzString, len(items))");
            b.line("for i, item := range items {");
            b.line("    raw[i] = azGoAzString(item)");
            b.line("}");
            b.line("var first *AzString");
            b.line("if len(raw) > 0 {");
            b.line("    first = &raw[0]");
            b.line("}");
            b.line(&format!("self_val := {copy}(first, uintptr(len(raw)))"));
            b.line("for i := range raw {");
            b.line("    AzString_delete(&raw[i])");
            b.line("}");
            wrap(b);
            b.dedent();
            b.line("}");
            b.blank();
        }
        VecItems::Wrapper(item) if ir.find_enum(item).is_some() => {
            // A tagged union is no wrapper in Go: its items are the native `Az*` values.
            let item_ffi = ffi_type_name(item);
            b.line(&format!(
                "// {go_name}FromList builds a `{}` from native `{item_ffi}` values (`copyFromPtr` clones them).",
                s.name
            ));
            b.line(&format!(
                "func {go_name}FromList(items []{item_ffi}) *{go_name} {{"
            ));
            b.indent();
            b.line("if cap(items) == 0 {");
            b.line(&format!("    items = make([]{item_ffi}, 1)[:0]"));
            b.line("}");
            b.line(&format!(
                "self_val := {copy}(&items[:1][0], uintptr(len(items)))"
            ));
            b.line("runtime.KeepAlive(items)");
            wrap(b);
            b.dedent();
            b.line("}");
            b.blank();
        }
        VecItems::Wrapper(item) | VecItems::Raw(item) => {
            let owning = has_destructor(item, ir);
            let item_go = sanitize_identifier(item);
            let item_ffi = ffi_type_name(item);
            b.line(&format!(
                "// {go_name}FromList builds a `{}` from clones of the items (the caller keeps its own).",
                s.name
            ));
            b.line(&format!(
                "func {go_name}FromList(items []*{item_go}) *{go_name} {{"
            ));
            b.indent();
            b.line(&format!("raw := make([]{item_ffi}, len(items))"));
            b.line("for i, item := range items {");
            if owning {
                b.line("    if item == nil || item.inner == nil {");
                b.line("        panic(\"azul: an item of the list is closed\")");
                b.line("    }");
                b.line("    raw[i] = *item.inner");
            } else {
                // a plain struct: the wrapper holds its value
                b.line("    raw[i] = item.inner");
            }
            b.line("}");
            b.line(&format!("var first *{item_ffi}"));
            b.line("if len(raw) > 0 {");
            b.line("    first = &raw[0]");
            b.line("}");
            b.line(&format!("self_val := {copy}(first, uintptr(len(raw)))"));
            b.line("runtime.KeepAlive(items)");
            wrap(b);
            b.dedent();
            b.line("}");
            b.blank();
        }
    }
}

/// `<Class>Create(field, ...)` for a struct that owns heap memory and is only its fields
/// (`ListViewRowCreate(cells, height)`): the value is built from the field values in declaration
/// order, which is the only way to make one, since the wrapper's storage is private.
///
/// A parameter has the type the field's setter takes: a number or a native value as it is, a text
/// as a Go `string`, a wrapper (consumed: its value moves into the new one and its finalizer is
/// disarmed) and an Option as a nil-able pointer (nil is None). A struct that has a `create` of
/// its own keeps that one (see [`owning_record_fields`]).
fn emit_record_create(
    b: &mut CodeBuilder,
    s: &StructDef,
    go_name: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    let Some(fields) = owning_record_fields(s, ir, config) else {
        return;
    };
    let ffi_name = ffi_type_name(&s.name);
    let mut params: Vec<String> = Vec::new();
    let mut moves: Vec<String> = Vec::new();
    for (f, _) in &fields {
        let Some(shape) = go_field_shape(f, ir, config) else {
            return;
        };
        let slot = format!("self_val.{}", super::types::go_field_name(&f.name));
        let param = go_param_name(&f.name);
        let (ty, value) = match (go_option(&f.type_name, ir, config), &shape) {
            (Some(p), GoFieldShape::Value { .. }) => {
                (p.param(), format!("azOptIn{}({})", f.type_name.trim(), param))
            }
            (_, GoFieldShape::Prim { ty }) => (ty.clone(), param.clone()),
            (_, GoFieldShape::Str { .. }) => ("string".to_string(), format!("azGoAzString({param})")),
            (_, GoFieldShape::Wrapper { go, .. }) => (format!("*{go}"), format!("{param}.Raw()")),
            (_, GoFieldShape::Value { ty, .. }) => (ty.clone(), param.clone()),
        };
        params.push(format!("{param} {ty}"));
        moves.push(format!("{slot} = {value}"));
    }
    let mut label = format!("{go_name}Create");
    while is_emitted_type_name(&label, ir, config) {
        label.push_str("Fn");
    }
    b.line(&format!(
        "// {label} builds a `{}` from its field values, in declaration order: a wrapper is",
        s.name
    ));
    b.line("// moved in (consumed), a string is copied and nil is None.");
    b.line(&format!("func {label}({}) *{go_name} {{", params.join(", ")));
    b.indent();
    b.line(&format!("var self_val {ffi_name}"));
    for m in &moves {
        b.line(m);
    }
    b.line(&format!("self := &{go_name}{{ inner: &self_val }}"));
    b.line(&format!(
        "runtime.SetFinalizer(self, func(x *{go_name}) {{ x.Close() }})"
    ));
    b.line("return self");
    b.dedent();
    b.line("}");
    b.blank();
}

/// The Go parameter name of a field (`first_row` -> `firstRow`), a keyword escaped.
fn go_param_name(field: &str) -> String {
    let pascal = snake_to_pascal(field);
    let mut chars = pascal.chars();
    let lower = match chars.next() {
        Some(c) => c.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    };
    if lower.starts_with(|c: char| c.is_ascii_digit()) {
        // Tuple-struct fields are named `0`, `1`, ... in api.json.
        return format!("f{lower}");
    }
    sanitize_identifier(&lower)
}

/// How one field of a wrapped struct is read and written.
enum GoFieldShape {
    /// A C primitive: read and written in place.
    Prim { ty: String },
    /// The string type: read as a Go `string` (the field is only read),
    /// written as a fresh native string after the old one is released.
    Str { delete: String },
    /// A heap-owning wrapper: read as a borrowed VIEW of the field, written
    /// by moving the argument in (`Raw()`) after the old value is released.
    Wrapper { go: String, delete: String },
    /// Any other value, as its Go-native `Az*` type. With a `_delete` the
    /// getter deep-copies (no `_clone`: no getter) and the setter releases
    /// the old value first.
    Value {
        ty: String,
        delete: Option<String>,
        clone: Option<String>,
    },
}

fn go_field_shape(
    f: &super::super::ir::FieldDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Option<GoFieldShape> {
    use super::super::ir::FieldRefKind;
    if !f.is_public || f.ref_kind != FieldRefKind::Owned {
        return None;
    }
    let t = f.type_name.trim();
    if t.is_empty() || t.contains(['<', '[', '*', '&']) {
        return None;
    }
    if let Some(p) = super::primitive_to_go(t) {
        if p.is_empty() {
            return None;
        }
        return Some(GoFieldShape::Prim { ty: p.to_string() });
    }
    if !config.should_include_type(t)
        || super::super::lang_csharp::wrappers::field_type_carries_callback(t, ir)
    {
        return None;
    }
    let ffi = ffi_type_name(t);
    let delete = has_destructor(t, ir).then(|| format!("{}_delete", ffi));
    if let Some(st) = ir.find_struct(t) {
        if matches!(st.category, TypeCategory::String) {
            return delete.map(|delete| GoFieldShape::Str { delete });
        }
        if let Some(delete) = delete.clone() {
            if should_emit_wrapper(st, ir, config) {
                return Some(GoFieldShape::Wrapper {
                    go: sanitize_identifier(t),
                    delete,
                });
            }
        }
    }
    let clone = ir
        .functions_for_class(t)
        .find(|f| f.kind == FunctionKind::DeepCopy)
        .map(|f| f.c_name.clone());
    Some(GoFieldShape::Value {
        ty: go_value_type(t, ir),
        delete,
        clone,
    })
}

/// Every method name the wrapper of `s` declares (here and in managed.rs):
/// a field accessor never re-declares one (the method wins).
fn wrapper_method_names(s: &StructDef, ir: &CodegenIR) -> std::collections::BTreeSet<String> {
    let mut taken: std::collections::BTreeSet<String> = [
        "Close",
        "Raw",
        "Inner",
        "Value",
        "Clone",
        "Equal",
        "PartialOrder",
        "Order",
        "Hash",
        // allow-api-name: Go's `fmt.Stringer` method, not the API class.
        "String",
    ]
    .iter()
    .map(|n| n.to_string())
    .collect();
    for f in ir.functions_for_class(&s.name) {
        if matches!(f.kind, FunctionKind::Method | FunctionKind::MethodMut) {
            taken.insert(sanitize_identifier(&idiomatic_method_name(&f.method_name)));
            if let Some(rest) = f.method_name.strip_prefix("set_on_") {
                taken.insert(format!("On{}", super::snake_to_pascal(rest)));
            }
        }
    }
    taken
}

/// Getter / setter methods for the public fields of a wrapped struct:
///
/// - a scalar reads and writes in place; a string reads as a Go `string`
///   (the field is not consumed) and writes a fresh native string after
///   releasing the old one;
/// - a heap-owning wrapper field reads as a BORROWED VIEW of the field
///   (`&T{ inner: &self.inner.F, borrowed: true }`), so nested writes
///   (`opts.WindowState().SetTitle("x")`) reach the parent; the setter
///   releases the old value and moves the argument in through `Raw()`
///   (which consumes an owned wrapper and clones a borrowed one);
/// - any other value reads as a copy (`opts.WindowState().Size().Dpi = 2`
///   does not compile, so a nested write is never silently lost: change the
///   copy and pass it to the setter).
///
/// A method of the same name wins: the getter is then `Get<Field>()`.
fn emit_field_accessors(
    b: &mut CodeBuilder,
    s: &StructDef,
    go_name: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    // A Vec / the string type: their fields are the buffer itself.
    // Callback wrappers / RefAny: plumbing. The capability-only
    // categories: no by-value fields to reach.
    let vec_shaped = super::super::ir::is_vec_field_count(s.fields.iter().map(|f| f.name.as_str()))
        && s.fields.first().is_some_and(|f| f.name == "ptr");
    if vec_shaped
        || s.callback_wrapper_info.is_some()
        || matches!(
            s.category,
            TypeCategory::Vec
                | TypeCategory::String
                | TypeCategory::RefAny
                | TypeCategory::Recursive
                | TypeCategory::VecRef
                | TypeCategory::Boxed
                | TypeCategory::GenericTemplate
                | TypeCategory::DestructorOrClone
                | TypeCategory::CallbackTypedef
        )
    {
        return;
    }
    let mut taken = wrapper_method_names(s, ir);
    for f in &s.fields {
        // A callback has no value form in Go: its setter takes a Go function.
        if f.is_public && f.ref_kind == super::super::ir::FieldRefKind::Owned {
            if let Some(cb) = callback_field_info(ir, &f.type_name) {
                let field = super::types::go_field_name(&f.name);
                let set_name = format!("Set{}", field);
                if taken.insert(set_name.clone()) {
                    emit_callback_field_setter(b, go_name, &set_name, f, &cb, ir);
                }
                continue;
            }
        }
        let Some(shape) = go_field_shape(f, ir, config) else {
            continue;
        };
        let field = super::types::go_field_name(&f.name);
        let slot = format!("self.inner.{}", field);
        // An Option field reads as `(T, bool)` and is written from a nil-able
        // pointer (nil is None).
        if let (Some(p), GoFieldShape::Value { delete, clone, .. }) =
            (go_option(&f.type_name, ir, config), &shape)
        {
            let name = f.type_name.trim();
            let copy = match (delete, clone) {
                (None, _) => Some(slot.clone()),
                (Some(_), Some(c)) => Some(format!("{c}(&{slot})")),
                (Some(_), None) => None,
            };
            let get_name = if taken.contains(&field) {
                format!("Get{}", field)
            } else {
                field.clone()
            };
            if let Some(copy) = copy {
                if taken.insert(get_name.clone()) {
                    b.line(&format!(
                        "// {} returns a copy of the `{}` field, and false when it is None.",
                        get_name, f.name
                    ));
                    b.line(&format!(
                        "func (self *{}) {}() ({}, bool) {{",
                        go_name,
                        get_name,
                        p.result()
                    ));
                    b.line(&format!("    return azOptTake{}({})", name, copy));
                    b.line("}");
                    b.blank();
                }
            }
            let set_name = format!("Set{}", field);
            if taken.insert(set_name.clone()) {
                b.line(&format!(
                    "// {} replaces the `{}` field (nil is None); the old value is released.",
                    set_name, f.name
                ));
                b.line(&format!("func (self *{}) {}(v {}) {{", go_name, set_name, p.param()));
                b.line(&format!("    nv := azOptIn{}(v)", name));
                if let Some(d) = delete {
                    b.line(&format!("    {d}(&{slot})"));
                }
                b.line(&format!("    {slot} = nv"));
                b.line("}");
                b.blank();
            }
            continue;
        }
        let (ty, getter, setter, get_doc, set_doc): (
            String,
            Option<Vec<String>>,
            Vec<String>,
            String,
            String,
        ) = match &shape {
            GoFieldShape::Prim { ty } => (
                ty.clone(),
                Some(vec![format!("return {slot}")]),
                vec![format!("{slot} = v")],
                format!("the `{}` field.", f.name),
                format!("replaces the `{}` field.", f.name),
            ),
            GoFieldShape::Str { delete } => (
                "string".to_string(),
                Some(vec![format!("return GoStr({slot})")]),
                vec![
                    "nv := azGoAzString(v)".to_string(),
                    format!("{delete}(&{slot})"),
                    format!("{slot} = nv"),
                ],
                format!("a copy of the `{}` field's text.", f.name),
                format!("replaces the `{}` field; the old string is released.", f.name),
            ),
            GoFieldShape::Wrapper { go, delete } => (
                format!("*{}", go),
                Some(vec![format!("return &{go}{{ inner: &{slot}, borrowed: true }}")]),
                vec![
                    "nv := v.Raw()".to_string(),
                    format!("{delete}(&{slot})"),
                    format!("{slot} = nv"),
                ],
                format!(
                    "the `{}` field as a borrowed view: changes made through it reach this \
                     value (valid while this value is open; Clone() it for an independent copy).",
                    f.name
                ),
                format!(
                    "moves v into the `{}` field; the old value is released and v is consumed \
                     (a borrowed v is cloned).",
                    f.name
                ),
            ),
            GoFieldShape::Value { ty, delete, clone } => {
                let getter = match (delete, clone) {
                    (None, _) => Some(vec![format!("return {slot}")]),
                    (Some(_), Some(c)) => Some(vec![format!("return {c}(&{slot})")]),
                    // Heap-owning without a deep copy: a shallow copy
                    // would be freed twice.
                    (Some(_), None) => None,
                };
                let mut setter = Vec::new();
                if let Some(d) = delete {
                    setter.push(format!("{d}(&{slot})"));
                }
                setter.push(format!("{slot} = v"));
                let get_doc = if delete.is_some() {
                    format!("a deep copy of the `{}` field.", f.name)
                } else {
                    format!(
                        "a copy of the `{}` field: change it and pass it to Set{}.",
                        f.name, field
                    )
                };
                let set_doc = if delete.is_some() {
                    format!("replaces the `{}` field; the old value is released.", f.name)
                } else {
                    format!("replaces the `{}` field.", f.name)
                };
                (ty.clone(), getter, setter, get_doc, set_doc)
            }
        };

        if let Some(body) = getter {
            let name = if taken.contains(&field) {
                format!("Get{}", field)
            } else {
                field.clone()
            };
            if !taken.contains(&name) {
                taken.insert(name.clone());
                b.line(&format!("// {} returns {}", name, get_doc));
                if let Some(d) = &f.doc {
                    b.line(&format!("// {}", d));
                }
                b.line(&format!("func (self *{}) {}() {} {{", go_name, name, ty));
                for l in &body {
                    b.line(&format!("    {}", l));
                }
                b.line("}");
                b.blank();
            }
        }
        let set_name = format!("Set{}", field);
        if !taken.contains(&set_name) {
            taken.insert(set_name.clone());
            b.line(&format!("// {} {}", set_name, set_doc));
            b.line(&format!("func (self *{}) {}(v {}) {{", go_name, set_name, ty));
            for l in &setter {
                b.line(&format!("    {}", l));
            }
            b.line("}");
            b.blank();
        }
    }
}

/// `Set<Field>(fn any)` for a field that holds a callback (or an Option of one): the setter takes
/// a Go function, a wrapper or the raw struct, registers a Go function through `azGo<Kind>Arg`,
/// and releases the old value. For an Option field, nil is None.
fn emit_callback_field_setter(
    b: &mut CodeBuilder,
    go_name: &str,
    set_name: &str,
    f: &super::super::ir::FieldDef,
    cb: &CallbackFieldInfo,
    ir: &CodegenIR,
) {
    let slot = format!("self.inner.{}", super::types::go_field_name(&f.name));
    let arg = format!("azGo{}Arg(fn)", cb.wrapper);
    let held = cb.option.as_deref().unwrap_or(&cb.wrapper);
    let ffi = ffi_type_name(held);
    let nil_note = if cb.option.is_some() { " (nil is None)" } else { "" };
    b.line(&format!(
        "// {} sets the `{}` field to a Go function, a *{} or an Az{}{}; the old value is released.",
        set_name, f.name, cb.wrapper, cb.wrapper, nil_note
    ));
    b.line(&format!("func (self *{}) {}(fn any) {{", go_name, set_name));
    if cb.option.is_some() {
        b.line(&format!("    nv := {ffi}_None()"));
        b.line("    if fn != nil {");
        b.line(&format!("        nv = {ffi}_Some({arg})"));
        b.line("    }");
    } else {
        b.line(&format!("    nv := {arg}"));
    }
    if has_destructor(held, ir) {
        b.line(&format!("    {ffi}_delete(&{slot})"));
    }
    b.line(&format!("    {slot} = nv"));
    b.line("}");
    b.blank();
}

/// Is `f` the constructor `layout_callback_factory_info` matched for its
/// class: a constructor / static factory whose single argument is the
/// factory's callback kind and which returns the class itself? The same
/// structural test the shared helper applies, so no method name is
/// special-cased here.
fn is_layout_factory_constructor(f: &FunctionDef, info: &LayoutCallbackFactoryInfo) -> bool {
    matches!(f.kind, FunctionKind::Constructor | FunctionKind::StaticMethod)
        && f.args.len() == 1
        && f.args[0]
            .callback_info
            .as_ref()
            .is_some_and(|ci| ci.callback_wrapper_name == info.callback_wrapper)
        && f.return_type
            .as_deref()
            .is_some_and(|r| r.trim() == info.class_name)
}

/// `v := <call>; ret := &<W>{ inner: &v }; SetFinalizer(...)` — box an
/// owned return in its wrapper (the value escapes to the Go heap).
fn emit_boxed_return(b: &mut CodeBuilder, var: &str, wrapper: &str, call: &str) {
    b.line(&format!("{}_val := {}", var, call));
    b.line(&format!("{} := &{}{{ inner: &{}_val }}", var, wrapper, var));
    b.line(&format!(
        "runtime.SetFinalizer({}, func(x *{}) {{ x.Close() }})",
        var, wrapper
    ));
}

// ============================================================================
// Static factories
// ============================================================================

fn emit_static_factory(
    b: &mut CodeBuilder,
    go_name: &str,
    f: &FunctionDef,
    self_arg: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
    has_delete: bool,
) {
    // `new` becomes `New<Type>` so users write `azul.NewApp(...)`.
    let mut method_label = if f.method_name == "new" {
        go_name.to_string()
    } else {
        // `default` -> `Default`, `from_string` -> `FromString`, etc.
        let pascal = idiomatic_method_name(&f.method_name);
        format!("{}{}", go_name, pascal)
    };

    // A class+method label can be a type name: `Keyring::support` produced
    // `KeyringSupport`, which `types.go` already declares as the alias of the
    // `KeyringSupport` enum, and the Go compiler rejected the package
    // (`KeyringSupport redeclared`, AZ_E2E scripting-b, 2026-12-04). Go has
    // one file-wide namespace, so a free function must not take a type's
    // name. `Fn` marks the free-function form; loop in case that is a type too.
    while method_label != go_name && is_emitted_type_name(&method_label, ir, config) {
        method_label.push_str("Fn");
    }

    for d in &f.doc {
        b.line(&format!("// {}", d));
    }

    let params = format_params(f, self_arg, /* skip_self */ false, ir, config);
    let call_args = format_call_args(f, self_arg, /* skip_self */ false, ir, config);

    let returns_self = f
        .return_type
        .as_deref()
        .map(|r| r.trim() == f.class_name)
        .unwrap_or(false);

    let owned_wrapper = if returns_self {
        None
    } else {
        f.return_type
            .as_deref()
            .and_then(|rt| owned_wrapper_return(rt, ir, config))
    };
    let borrowed_wrapper = if returns_self {
        None
    } else {
        f.return_type
            .as_deref()
            .and_then(|rt| borrowed_wrapper_return(rt, ir, config))
    };

    let return_ty = match (&f.return_type, returns_self) {
        (None, _) => "".to_string(),
        (Some(_), true) => format!("*{}", go_name),
        (Some(rt), false) => {
            if let Some((w, _)) = &owned_wrapper {
                format!("*{}", w)
            } else if let Some((w, _)) = &borrowed_wrapper {
                format!("*{}", w)
            } else if let Some((ty, _)) = go_optional_return(rt, ir, config) {
                ty
            } else {
                map_return_type(rt, ir)
            }
        },
    };
    // An Option / Result return: `(T, bool)` / `(T, error)` through its helper.
    let optional_helper = (!returns_self && owned_wrapper.is_none() && borrowed_wrapper.is_none())
        .then(|| f.return_type.as_deref())
        .flatten()
        .and_then(|rt| go_optional_return(rt, ir, config))
        .map(|(_, helper)| helper);

    let header = if return_ty.is_empty() {
        format!("func {}({}) {{", method_label, params)
    } else {
        format!("func {}({}) {} {{", method_label, params, return_ty)
    };
    b.line(&header);
    b.indent();
    for name in slice_keep_alive(f, self_arg, /* skip_self */ false, ir, config) {
        b.line(&format!("defer runtime.KeepAlive({})", name));
    }

    // The raw layer is named after the api.json C name; the `Struct`
    // symbol substitution for callback-wrapper args happens inside it.
    let call = format!("{}({})", f.c_name, call_args);

    if let Some(helper) = &optional_helper {
        b.line(&format!("return {}({})", helper, call));
    } else if returns_self {
        if has_delete {
            emit_boxed_return(b, "self", go_name, &call);
        } else {
            b.line(&format!("self := &{}{{ inner: {} }}", go_name, call));
        }
        b.line("return self");
    } else if let Some((w, owning)) = &owned_wrapper {
        if *owning {
            emit_boxed_return(b, "ret", w, &call);
        } else {
            b.line(&format!("ret := &{}{{ inner: {} }}", w, call));
        }
        b.line("return ret");
    } else if return_ty.is_empty() {
        b.line(&call);
    } else {
        b.line(&format!("return {}", call));
    }

    b.dedent();
    b.line("}");
    b.blank();
}

// ============================================================================
// Instance methods
// ============================================================================

fn emit_instance_method(
    b: &mut CodeBuilder,
    go_name: &str,
    f: &FunctionDef,
    self_arg: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
    clone: bool,
) {
    let method_label = if clone {
        "Clone".to_string()
    } else {
        idiomatic_method_name(&f.method_name)
    };
    let safe_method = sanitize_identifier(&method_label);

    for d in &f.doc {
        b.line(&format!("// {}", d));
    }

    let params = format_params(f, self_arg, /* skip_self */ true, ir, config);
    let user_call_args = format_call_args(f, self_arg, /* skip_self */ true, ir, config);

    let returns_self = f
        .return_type
        .as_deref()
        .map(|r| r.trim() == f.class_name)
        .unwrap_or(false);

    let owned_wrapper = if returns_self {
        None
    } else {
        f.return_type
            .as_deref()
            .and_then(|rt| owned_wrapper_return(rt, ir, config))
    };
    let borrowed_wrapper = if returns_self {
        None
    } else {
        f.return_type
            .as_deref()
            .and_then(|rt| borrowed_wrapper_return(rt, ir, config))
    };

    let return_ty = match (&f.return_type, returns_self) {
        (None, _) => "".to_string(),
        (Some(_), true) => format!("*{}", go_name),
        (Some(rt), false) => {
            if let Some((w, _)) = &owned_wrapper {
                format!("*{}", w)
            } else if let Some((w, _)) = &borrowed_wrapper {
                format!("*{}", w)
            } else if let Some((ty, _)) = go_optional_return(rt, ir, config) {
                ty
            } else {
                map_return_type(rt, ir)
            }
        },
    };
    // An Option / Result return: `(T, bool)` / `(T, error)` through its helper.
    let optional_helper = (!returns_self && owned_wrapper.is_none() && borrowed_wrapper.is_none())
        .then(|| f.return_type.as_deref())
        .flatten()
        .and_then(|rt| go_optional_return(rt, ir, config))
        .map(|(_, helper)| helper);

    let header = if return_ty.is_empty() {
        format!("func (self *{}) {}({}) {{", go_name, safe_method, params)
    } else {
        format!(
            "func (self *{}) {}({}) {} {{",
            go_name, safe_method, params, return_ty
        )
    };
    b.line(&header);
    b.indent();
    for name in slice_keep_alive(f, self_arg, /* skip_self */ true, ir, config) {
        b.line(&format!("defer runtime.KeepAlive({})", name));
    }

    // Some C ABIs take self by VALUE (e.g.
    // `AzScrollIntoViewOptions_withInstant(AzScrollIntoViewOptions self, ...)`)
    // rather than by pointer: the first arg's ref_kind is Owned. The raw
    // layer then takes the native value, which consumes the wrapper.
    let self_by_value = f
        .args
        .first()
        .map(|a| matches!(a.ref_kind, ArgRefKind::Owned))
        .unwrap_or(false);

    let self_has_delete = has_destructor(&f.class_name, ir);
    let self_expr = match (self_has_delete, self_by_value) {
        (true, true) => "*self.inner",
        (true, false) => "self.inner",
        (false, true) => "self.inner",
        (false, false) => "&self.inner",
    };

    let call_args_full = if user_call_args.is_empty() {
        self_expr.to_string()
    } else {
        format!("{}, {}", self_expr, user_call_args)
    };
    let call = format!("{}({})", f.c_name, call_args_full);

    // A by-value self is moved into the callee: the wrapper must neither
    // free the stale bytes (Close/finalizer) nor be used again.
    let consume_self = |b: &mut CodeBuilder| {
        if self_by_value {
            if self_has_delete {
                b.line("self.inner = nil");
            }
            b.line("runtime.SetFinalizer(self, nil)");
        }
    };

    if let Some(helper) = &optional_helper {
        if self_by_value {
            b.line(&format!("raw_ret := {}", call));
            consume_self(b);
            b.line(&format!("return {}(raw_ret)", helper));
        } else {
            b.line(&format!("return {}({})", helper, call));
        }
    } else if returns_self {
        if self_has_delete {
            emit_boxed_return(b, "ret", go_name, &call);
        } else {
            b.line(&format!("ret := &{}{{ inner: {} }}", go_name, call));
        }
        consume_self(b);
        b.line("return ret");
    } else if let Some((w, owning)) = &owned_wrapper {
        if *owning {
            emit_boxed_return(b, "ret", w, &call);
        } else {
            b.line(&format!("ret := &{}{{ inner: {} }}", w, call));
        }
        consume_self(b);
        b.line("return ret");
    } else if let Some((w, has_del)) = &borrowed_wrapper {
        b.line(&format!("raw_ret := {}", call));
        b.line("if raw_ret == nil {");
        b.line("    return nil");
        b.line("}");
        if *has_del {
            b.line(&format!("ret := &{}{{ inner: raw_ret, borrowed: true }}", w));
        } else {
            b.line(&format!("ret := &{}{{ inner: *raw_ret }}", w));
        }
        consume_self(b);
        b.line("return ret");
    } else if return_ty.is_empty() {
        b.line(&call);
        consume_self(b);
    } else if self_by_value {
        b.line(&format!("ret := {}", call));
        consume_self(b);
        b.line("return ret");
    } else {
        b.line(&format!("return {}", call));
    }

    b.dedent();
    b.line("}");
    b.blank();
}

// ============================================================================
// Argument / type formatting
// ============================================================================

fn format_params(
    f: &FunctionDef,
    self_arg: &str,
    skip_self: bool,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> String {
    let args = &f.args;
    let mut out = Vec::new();
    // When skip_self is set this is an instance method — the first IR
    // arg IS the implicit self regardless of how api.json named it.
    let iter: Box<dyn Iterator<Item = &super::super::ir::FunctionArg>> =
        if skip_self && !args.is_empty() {
            Box::new(args.iter().skip(1))
        } else {
            Box::new(args.iter())
        };
    for a in iter {
        if is_self_arg(&a.name, self_arg) {
            continue;
        }
        let ty = if host_callback_arg(a, ir).is_some()
            || core_callback_arg(f, a, ir).is_some()
            || go_slice_arg(a, ir, config).is_some()
        {
            "any".to_string()
        } else {
            map_arg_type(&a.type_name, a.ref_kind, ir, config)
        };
        out.push(format!("{} {}", sanitize_identifier(&a.name), ty));
    }
    out.join(", ")
}

fn format_call_args(
    f: &FunctionDef,
    self_arg: &str,
    skip_self: bool,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> String {
    let args = &f.args;
    let mut out = Vec::new();
    let iter: Box<dyn Iterator<Item = &super::super::ir::FunctionArg>> =
        if skip_self && !args.is_empty() {
            Box::new(args.iter().skip(1))
        } else {
            Box::new(args.iter())
        };
    for a in iter {
        if is_self_arg(&a.name, self_arg) {
            continue;
        }
        let var_name = sanitize_identifier(&a.name);
        if let Some(kind) = host_callback_arg(a, ir) {
            out.push(format!("azGo{}Arg({})", kind, var_name));
        } else if core_callback_arg(f, a, ir).is_some() || go_slice_arg(a, ir, config).is_some() {
            out.push(format!(
                "azGo{}Arg({})",
                sanitize_identifier(a.type_name.trim()),
                var_name
            ));
        } else if let (ArgRefKind::Owned, true) =
            (a.ref_kind, go_option(&a.type_name, ir, config).is_some())
        {
            out.push(format!("azOptIn{}({})", a.type_name.trim(), var_name));
        } else if is_refany_type(&a.type_name, ir) {
            // `any` on the Go side. A consuming parameter gets its own
            // reference (a fresh handle, or a clone of a caller's *RefAny);
            // a borrowing one just sees the wrapper's value.
            if a.ref_kind == ArgRefKind::Owned {
                out.push(format!("azGoRefAnyOwned({})", var_name));
            } else {
                out.push(format!("RefAnyWrap({}).inner", var_name));
            }
        } else if let Some(s) = ir.find_struct(&a.type_name) {
            if should_emit_wrapper(s, ir, config) {
                if a.ref_kind == super::super::ir::ArgRefKind::Owned {
                    out.push(format!("{}.Raw()", var_name));
                } else if has_destructor(&s.name, ir) {
                    out.push(format!("{}.inner", var_name));
                } else {
                    out.push(format!("&{}.inner", var_name));
                }
            } else {
                out.push(var_name);
            }
        } else {
            out.push(var_name);
        }
    }
    out.join(", ")
}

/// The parameters that take a Go slice of wrappers. The call copies their raw values, and the
/// wrappers own the native memory behind them, so each one is kept alive until the call returned.
fn slice_keep_alive(
    f: &FunctionDef,
    self_arg: &str,
    skip_self: bool,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Vec<String> {
    f.args
        .iter()
        .skip(usize::from(skip_self))
        .filter(|a| !is_self_arg(&a.name, self_arg))
        .filter(|a| matches!(go_slice_arg(a, ir, config), Some(GoSliceItems::Wrapper { .. })))
        .map(|a| sanitize_identifier(&a.name))
        .collect()
}

fn is_self_arg(name: &str, self_arg: &str) -> bool {
    name == "self"
        || name == "&self"
        || name == "&mut self"
        || (!self_arg.is_empty() && name == self_arg)
}

/// Go-native type of an argument as the raw layer spells it.
pub(crate) fn map_arg_type(type_name: &str, ref_kind: ArgRefKind, ir: &CodegenIR, config: &CodegenConfig) -> String {
    let base = go_value_type(type_name, ir);
    if is_refany_type(type_name, ir) {
        return "any".to_string();
    }
    if ref_kind == ArgRefKind::Owned {
        if let Some(p) = go_option(type_name, ir, config) {
            return p.param();
        }
    }
    if let Some(s) = ir.find_struct(type_name) {
        if should_emit_wrapper(s, ir, config) {
            return format!("*{}", sanitize_identifier(&s.name));
        }
    }
    match ref_kind {
        ArgRefKind::Owned => base,
        ArgRefKind::Ref | ArgRefKind::RefMut | ArgRefKind::Ptr | ArgRefKind::PtrMut => {
            go_pointer_to(&base)
        }
    }
}

/// Go-native type of a return as the raw layer spells it.
pub(crate) fn map_return_type(ty: &str, ir: &CodegenIR) -> String {
    let t = ty.trim();
    if t == "()" || t == "void" || t == "c_void" {
        return String::new();
    }
    go_value_type(t, ir)
}

// ============================================================================
// Trait entry points
// ============================================================================

/// Give the auto-generated trait exports a Go name.
///
/// libazul exports `Az{T}_partialEq`, `_partialCmp`, `_cmp`, `_hash` and
/// `_toDbgString` for every class whose api.json `derive` list asks for them.
/// Only the kinds a class actually exports are emitted, so a type that
/// declares no `Hash` gets no `Hash()`.
fn emit_trait_methods(b: &mut CodeBuilder, go_name: &str, class_name: &str, ir: &CodegenIR) {
    let ffi = ffi_type_name(class_name);
    let has_delete = has_destructor(class_name, ir);
    let self_expr = if has_delete {
        "self.inner"
    } else {
        "&self.inner"
    };
    let other_expr = if has_delete {
        "other.inner"
    } else {
        "&other.inner"
    };
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for f in ir.functions_for_class(class_name) {
        let name = match f.kind {
            FunctionKind::PartialEq => "Equal",
            FunctionKind::PartialCmp => "PartialOrder",
            FunctionKind::Cmp => "Order",
            FunctionKind::Hash => "Hash",
            // allow-api-name: `String` here is Go's Stringer method, which
            // merely spells the same word as the API class of that name.
            FunctionKind::DebugToString => "String",
            _ => continue,
        };
        if !seen.insert(name) {
            continue;
        }
        b.blank();
        match f.kind {
            FunctionKind::PartialEq => {
                b.line("// Equal reports structural equality, delegating to the Rust PartialEq.");
                b.line(&format!("func (self *{go_name}) Equal(other *{go_name}) bool {{"));
                b.line(&format!("    return {ffi}_partialEq({self_expr}, {other_expr})"));
                b.line("}");
            }
            FunctionKind::PartialCmp => {
                b.line("// PartialOrder delegates to the Rust PartialOrd. The C ABI answers");
                b.line("// 0 = less, 1 = equal, 2 = greater.");
                b.line(&format!("func (self *{go_name}) PartialOrder(other *{go_name}) uint8 {{"));
                b.line(&format!("    return {ffi}_partialCmp({self_expr}, {other_expr})"));
                b.line("}");
            }
            FunctionKind::Cmp => {
                b.line("// Order delegates to the Rust Ord. Same encoding as PartialOrder.");
                b.line(&format!("func (self *{go_name}) Order(other *{go_name}) uint8 {{"));
                b.line(&format!("    return {ffi}_cmp({self_expr}, {other_expr})"));
                b.line("}");
            }
            FunctionKind::Hash => {
                b.line("// Hash delegates to the Rust Hash, as a 64-bit digest.");
                b.line(&format!("func (self *{go_name}) Hash() uint64 {{"));
                b.line(&format!("    return {ffi}_hash({self_expr})"));
                b.line("}");
            }
            FunctionKind::DebugToString => {
                b.line("// String is the Rust `{:#?}` rendering; it implements fmt.Stringer.");
                b.line("// The AzString the ABI hands back owns its buffer and GoStr only");
                b.line("// copies, so it is freed here rather than leaked once per call.");
                b.line(&format!("func (self *{go_name}) String() string {{"));
                b.line(&format!("    s := {ffi}_toDbgString({self_expr})"));
                b.line("    defer AzString_delete(&s)");
                b.line("    return GoStr(s)");
                b.line("}");
            }
            _ => unreachable!(),
        }
    }
}

/// The trait entry points of enums and tagged unions, as methods on the
/// Go-native type itself (`func (self AzUpdate) Equal(other AzUpdate) bool`)
/// plus a package-level `<Name>Default()` for the Rust `Default`.
fn emit_enum_trait_methods(b: &mut CodeBuilder, ir: &CodegenIR, config: &CodegenConfig) {
    let mut classes: Vec<&str> = ir
        .enums
        .iter()
        .filter(|e| config.should_include_type(&e.name) && e.generic_params.is_empty())
        .map(|e| e.name.as_str())
        .collect();
    classes.extend(
        ir.type_aliases
            .iter()
            .filter(|t| config.should_include_type(&t.name) && t.monomorphized_def.is_some())
            .map(|t| t.name.as_str()),
    );
    for class_name in classes {
        let ffi = ffi_type_name(class_name);
        let bare = class_name;
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for f in ir.functions_for_class(class_name) {
            let name = match f.kind {
                FunctionKind::PartialEq => "Equal",
                FunctionKind::PartialCmp => "PartialOrder",
                FunctionKind::Cmp => "Order",
                FunctionKind::Hash => "Hash",
                // allow-api-name: Go's Stringer method name, as above.
                FunctionKind::DebugToString => "String",
                FunctionKind::DeepCopy => "Clone",
                FunctionKind::Default => "Default",
                _ => continue,
            };
            if !seen.insert(name) {
                continue;
            }
            b.blank();
            match f.kind {
                FunctionKind::DeepCopy => {
                    b.line("// Clone is a deep copy, delegating to the Rust Clone.");
                    b.line(&format!("func (self *{ffi}) Clone() {ffi} {{"));
                    b.line(&format!("    return {ffi}_clone(self)"));
                    b.line("}");
                }
                FunctionKind::Default => {
                    b.line(&format!("// {bare}Default is the Rust Default."));
                    b.line(&format!("func {bare}Default() {ffi} {{"));
                    b.line(&format!("    return {ffi}_createDefault()"));
                    b.line("}");
                }
                FunctionKind::PartialEq => {
                    b.line("// Equal reports structural equality, delegating to the Rust PartialEq.");
                    b.line(&format!("func (self *{ffi}) Equal(other *{ffi}) bool {{"));
                    b.line(&format!("    return {ffi}_partialEq(self, other)"));
                    b.line("}");
                }
                FunctionKind::PartialCmp => {
                    b.line("// PartialOrder delegates to the Rust PartialOrd. The C ABI answers");
                    b.line("// 0 = less, 1 = equal, 2 = greater.");
                    b.line(&format!("func (self *{ffi}) PartialOrder(other *{ffi}) uint8 {{"));
                    b.line(&format!("    return {ffi}_partialCmp(self, other)"));
                    b.line("}");
                }
                FunctionKind::Cmp => {
                    b.line("// Order delegates to the Rust Ord. Same encoding as PartialOrder.");
                    b.line(&format!("func (self *{ffi}) Order(other *{ffi}) uint8 {{"));
                    b.line(&format!("    return {ffi}_cmp(self, other)"));
                    b.line("}");
                }
                FunctionKind::Hash => {
                    b.line("// Hash delegates to the Rust Hash, as a 64-bit digest.");
                    b.line(&format!("func (self *{ffi}) Hash() uint64 {{"));
                    b.line(&format!("    return {ffi}_hash(self)"));
                    b.line("}");
                }
                FunctionKind::DebugToString => {
                    b.line("// String is the Rust `{:#?}` rendering; it implements fmt.Stringer.");
                    b.line(&format!("func (self *{ffi}) String() string {{"));
                    b.line(&format!("    s := {ffi}_toDbgString(self)"));
                    b.line("    defer AzString_delete(&s)");
                    b.line("    return GoStr(s)");
                    b.line("}");
                }
                _ => unreachable!(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::ir::{EnumVariantDef, EnumVariantKind};
    use super::super::super::lang_csharp::wrappers::tests::field_fixture_ir;
    use super::super::types::tests::{plain_enum, plain_struct};
    use super::*;

    fn gen() -> String {
        generate(&field_fixture_ir(), &CodegenConfig::c_header()).expect("wrappers.go")
    }

    /// `Keyring::support` (a static method) is labelled `KeyringSupport` by the
    /// class+method rule, which is already the enum alias `types.go` declares.
    /// Go has one namespace, so the package did not compile (AZ_E2E
    /// scripting-b, 2026-12-04). The free function gets an `Fn` suffix instead.
    #[test]
    fn a_static_factory_does_not_take_a_type_name() {
        let mut ir = CodegenIR::new();
        ir.enums.push(plain_enum(
            "KeyringSupport",
            "C",
            vec![EnumVariantDef {
                name: "Hardware".into(),
                doc: None,
                kind: EnumVariantKind::Unit,
            }],
        ));
        ir.structs.push(plain_struct("Keyring", vec![]));
        ir.functions.push(FunctionDef {
            c_name: "AzKeyring_support".into(),
            class_name: "Keyring".into(),
            method_name: "support".into(),
            kind: FunctionKind::StaticMethod,
            args: vec![],
            return_type: Some("KeyringSupport".into()),
            fn_body: Some("body".into()),
            doc: vec![],
            is_const: false,
            is_unsafe: false,
        });

        let config = CodegenConfig::c_header();
        let types = super::super::types::generate(&ir, &config).expect("types.go");
        let wrappers = generate(&ir, &config).expect("wrappers.go");

        assert!(
            types.contains("type KeyringSupport = AzKeyringSupport"),
            "the enum alias is declared:\n{types}"
        );
        assert!(
            !wrappers.contains("func KeyringSupport("),
            "a free function took the enum's name:\n{wrappers}"
        );
        assert!(
            wrappers.contains("func KeyringSupportFn("),
            "the colliding free function is renamed:\n{wrappers}"
        );
    }

    /// The text of `func (self *<recv>) <name>(` up to its closing brace.
    fn method(out: &str, recv: &str, name: &str) -> String {
        let head = format!("func (self *{}) {}(", recv, name);
        let start = out.find(&head).unwrap_or_else(|| panic!("no {recv}.{name}:\n{out}"));
        let rest = &out[start..];
        let end = rest.find("\n}\n").map(|e| e + 3).unwrap_or(rest.len());
        rest[..end].to_string()
    }

    fn before(hay: &str, a: &str, b: &str) -> bool {
        match (hay.find(a), hay.find(b)) {
            (Some(x), Some(y)) => x < y,
            _ => false,
        }
    }

    #[test]
    fn a_string_field_reads_as_a_go_string_without_consuming_it() {
        let out = gen();
        let get = method(&out, "FullWindowState", "Title");
        assert!(get.contains("func (self *FullWindowState) Title() string {"), "{get}");
        assert!(get.contains("return GoStr(self.inner.Title)"), "{get}");
    }

    #[test]
    fn a_string_setter_frees_the_old_string_before_storing_the_new_one() {
        let out = gen();
        let set = method(&out, "FullWindowState", "SetTitle");
        assert!(set.contains("func (self *FullWindowState) SetTitle(v string) {"), "{set}");
        assert!(set.contains("nv := azGoAzString(v)"), "{set}");
        assert!(
            before(&set, "AzString_delete(&self.inner.Title)", "self.inner.Title = nv"),
            "{set}"
        );
    }

    #[test]
    fn a_heap_owning_field_is_a_borrowed_view_so_nested_writes_reach_the_parent() {
        let out = gen();
        let get = method(&out, "WindowCreateOptions", "WindowState");
        assert!(
            get.contains("return &FullWindowState{ inner: &self.inner.WindowState, borrowed: true }"),
            "{get}"
        );
        let set = method(&out, "WindowCreateOptions", "SetWindowState");
        assert!(set.contains("SetWindowState(v *FullWindowState) {"), "{set}");
        // Raw() consumes an owned wrapper and clones a borrowed one.
        assert!(set.contains("nv := v.Raw()"), "{set}");
        assert!(
            before(
                &set,
                "AzFullWindowState_delete(&self.inner.WindowState)",
                "self.inner.WindowState = nv"
            ),
            "{set}"
        );
    }

    #[test]
    fn scalar_and_pod_fields_are_plain_copies() {
        let out = gen();
        let checked = method(&out, "CheckBoxState", "Checked");
        assert!(checked.contains("Checked() bool {"), "{checked}");
        assert!(checked.contains("return self.inner.Checked"), "{checked}");
        let set = method(&out, "CheckBoxState", "SetChecked");
        assert!(set.contains("self.inner.Checked = v"), "{set}");
        let size = method(&out, "FullWindowState", "Size");
        assert!(size.contains("Size() AzWindowSize {"), "{size}");
        let set_size = method(&out, "FullWindowState", "SetSize");
        assert!(set_size.contains("self.inner.Size = v"), "{set_size}");
        assert!(!set_size.contains("_delete"), "{set_size}");
    }

    #[test]
    fn a_method_of_the_same_name_wins_but_the_field_stays_writable() {
        let out = gen();
        // Label has a `text()` method: the getter steps aside, the setter stays.
        assert!(out.contains("func (self *Label) Text() *String {"), "{out}");
        assert!(out.contains("func (self *Label) GetText() string {"), "{out}");
        assert!(out.contains("func (self *Label) SetText(v string) {"), "{out}");
        // TextInputState's `get_text` does not collide with `Text`.
        assert!(out.contains("func (self *TextInputState) GetText() *U32Vec {"), "{out}");
        assert!(out.contains("func (self *TextInputState) Text() *U32Vec {"), "{out}");
        assert!(out.contains("func (self *TextInputState) SetText(v *U32Vec) {"), "{out}");
    }

    #[test]
    fn inner_hands_out_the_value_without_taking_ownership() {
        let out = gen();
        let owned = method(&out, "FullWindowState", "Inner");
        assert!(owned.contains("Inner() *AzFullWindowState {"), "{owned}");
        assert!(owned.contains("return self.inner"), "{owned}");
        assert!(!owned.contains("SetFinalizer"), "{owned}");
        let pod = method(&out, "CheckBoxState", "Inner");
        assert!(pod.contains("return &self.inner"), "{pod}");
    }

    #[test]
    fn vec_and_string_wrappers_get_no_field_accessors() {
        let out = gen();
        assert!(!out.contains("func (self *U8Vec) Len("), "{out}");
        assert!(!out.contains("func (self *String) Vec("), "{out}");
    }

    #[test]
    fn the_string_helper_builds_a_fresh_native_string() {
        let out = super::super::managed::generate(&field_fixture_ir(), &CodegenConfig::c_header())
            .expect("callbacks.go");
        assert!(out.contains("func azGoAzString(s string) AzString {"), "{out}");
    }
}
