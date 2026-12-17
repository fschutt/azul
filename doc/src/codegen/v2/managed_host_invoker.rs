//! Shared host-invoker codegen helpers — data utilities used by every
//! managed-FFI language adapter (Lua, Ruby, PHP, Node-koffi, Common Lisp,
//! C#, Java, Kotlin, PowerShell, Perl, OCaml, …).
//!
//! ## What this module is
//!
//! The host-invoker pattern (see `azul_core::host_invoker`) lets managed
//! runtimes register a per-callback-kind closure with libazul; the static
//! thunk inside libazul then dispatches across the C-ABI on every fire.
//! Each language's `lang_<X>/managed.rs` is responsible for emitting the
//! per-language syntax — `ffi.cdef[[…]]` for LuaJIT, `attach_function`
//! for ruby-ffi, `[DllImport]` for C#, `cffi:defcfun` for Common Lisp,
//! and so on. The structure of the prelude is identical across languages,
//! but the surface syntax differs enough that a single text-template
//! engine would be more obfuscation than help.
//!
//! What *is* identical, and therefore lives here:
//!
//! * **The kinds** — every callback wrapper struct (by structure: one callback-typedef field and
//!   one `OptionRefAny` context, see `ir_builder::link_callback_wrappers`). The engine applies
//!   `impl_managed_callback!` to each of them (`bug_classes::every_callback_wrapper_is_host_invokable`
//!   holds the two sets equal), so no list is kept by hand.
//! * **IR filtering** — given the IR, return the callback typedefs that have a wrapper.
//! * **Type-name mapping** — Rust IR primitive → cdef C name (`u32` → `uint32_t`, `f64` → `double`,
//!   …). Every adapter needs this for the per-kind invoker signature.
//! * **Arg-name normalisation** — the IR sometimes carries empty arg names; emitters must fall back
//!   to a positional default.
//! * **Return-presence** — does the callback return a non-void value, i.e. does the host-side
//!   invoker need an out-pointer parameter?
//!
//! The Lua/Ruby adapters previously each carried their own copy of these
//! helpers; this module is the single source of truth they delegate to.

use super::ir::{CallbackTypedefDef, CodegenIR};

/// The callback typedefs that have a wrapper struct: the kinds libazul has a
/// host-invoker thunk for (`Az<Wrapper>_createFromHostHandle`,
/// `AzApp_set<Wrapper>Invoker`), and every managed binding registers.
///
/// A kind whose callback runs on a worker thread (`ThreadCallback`) must take
/// the host VM lock in its invoker before dispatching (`PyGILState_Ensure`,
/// `rb_thread_call_with_gvl`, `AttachCurrentThread`, ...); single-threaded
/// interpreters (Lua, Perl, PHP) cannot receive it and use the writeback
/// pattern instead.
pub fn host_invoker_kinds(ir: &CodegenIR) -> impl Iterator<Item = &CallbackTypedefDef> {
    ir.callback_typedefs.iter().filter(|cb| cb.wrapper.is_some())
}

/// The wrapper struct of a callback typedef (`"CallbackType"` ->
/// `"Callback"`): the identifier of the kind in C-ABI exports
/// (`AzCallback_createFromHostHandle`, `AzApp_setCallbackInvoker`) and in
/// language-side dispatch tables. A typedef without a wrapper keeps its name
/// minus `Type`, which only names its trampolines.
pub fn wrapper_name(cb: &CallbackTypedefDef) -> &str {
    cb.wrapper
        .as_deref()
        .unwrap_or_else(|| cb.name.strip_suffix("Type").unwrap_or(cb.name.as_str()))
}

/// Is `type_name` a callback wrapper struct (one callback-typedef field, one
/// `OptionRefAny` context)? Decided by the struct's shape, never its name.
pub fn is_callback_wrapper(ir: &CodegenIR, type_name: &str) -> bool {
    ir.find_struct(type_name.trim())
        .is_some_and(|s| s.callback_wrapper_info.is_some())
}

/// The function-pointer typedef a callback wrapper holds (`"Callback"` ->
/// `"CallbackType"`): what the raw `<fn>(..)` and `<fn>WithCtx(..)` shadow
/// exports take in place of the wrapper. `None` for a type that is not a
/// callback wrapper.
pub fn callback_typedef_for(ir: &CodegenIR, wrapper: &str) -> Option<String> {
    ir.find_struct(wrapper.trim())?
        .callback_wrapper_info
        .as_ref()
        .map(|info| info.callback_typedef_name.clone())
}

/// Does `func` (an API function) have a callback argument - see
/// [`is_callback_wrapper_arg`]? Mirrors the dll-internal emitter's
/// pair-pattern detection exactly.
///
/// Functions matching this predicate are exported from libazul as a
/// TRIPLE, not with the literal api.json signature:
///
///   - `<c_name>(…, cb: Az<Kind>CallbackType)` — raw fn-ptr form (native C/C++/Zig/Go users; ctx =
///     None).
///   - `<c_name>WithCtx(…, cb: Az<Kind>CallbackType, cb_ctx: AzOptionRefAny)` — fn-ptr +
///     host-handle ctx, destructured.
///   - `<c_name>Struct(…, cb: Az<Kind>Callback)` — the WHOLE wrapper struct by value (the literal
///     api.json shape). This is the form managed-FFI bindings must link: they receive the wrapper
///     from `Az<Kind>Callback_createFromHostHandle` and pass it through without destructuring, so
///     the host-handle ctx survives.
///
/// HISTORY (2026-07-04): every managed binding used to declare
/// `<c_name>` with the wrapper-struct signature — an ABI mismatch
/// (the C fn takes a bare fn ptr; on arm64 the by-value struct goes
/// by pointer), so the DLL stored a heap pointer as the callback and
/// clicking executed heap memory → EXC_BAD_ACCESS in every managed
/// language. See `managed_c_symbol`.
pub fn has_callback_wrapper_arg(func: &super::ir::FunctionDef) -> bool {
    // Only API functions get the pair/triple emit. Trait functions (Delete,
    // DeepCopy, …) on the wrapper type itself and enum-variant constructors
    // (OptionCallback::Some) keep their literal signature.
    func.kind.is_api_function() && func.args.iter().any(|a| is_callback_wrapper_arg(func, a))
}

/// For an argument the shadow C API covers (see [`is_callback_wrapper_arg`]):
/// the function-pointer typedef the raw `<fn>` and `<fn>WithCtx` variants take
/// in place of the wrapper. `None` for any other argument.
pub fn shadow_callback_typedef<'a>(
    func: &super::ir::FunctionDef,
    arg: &'a super::ir::FunctionArg,
) -> Option<&'a str> {
    if is_callback_wrapper_arg(func, arg) {
        arg.callback_info
            .as_ref()
            .map(|ci| ci.callback_typedef_name.as_str())
    } else {
        None
    }
}

/// Is `arg` of `func` a callback argument the shadow C API covers: not the
/// receiver, and presented as its callback wrapper? The IR presents every
/// callback argument of an API function as its wrapper
/// (`ir_builder::build_function_def`), except in the wrapper's own
/// constructors, which take the bare function pointer to BUILD the wrapper.
pub fn is_callback_wrapper_arg(func: &super::ir::FunctionDef, arg: &super::ir::FunctionArg) -> bool {
    func.kind.is_api_function()
        && !func.is_receiver_arg(arg)
        && arg
            .callback_info
            .as_ref()
            .is_some_and(|ci| ci.callback_wrapper_name == arg.type_name.trim())
}

/// The C symbol a managed-FFI binding must bind for `func`.
///
/// For functions with a callback-wrapper arg this is the
/// `<c_name>Struct` variant (whole wrapper struct by value — matches
/// the signature managed bindings already declare from api.json);
/// everything else binds `<c_name>` unchanged. Language emitters keep
/// their language-side method name derived from `c_name` so wrapper
/// call sites don't churn — only the linked symbol differs.
pub fn managed_c_symbol(func: &super::ir::FunctionDef) -> String {
    if has_callback_wrapper_arg(func) {
        format!("{}Struct", func.c_name)
    } else {
        func.c_name.clone()
    }
}

/// Look up the ctx-equivalent field name for a callback wrapper struct.
/// Every callback wrapper is `{ cb, <ctx_field> }`
/// where the `<ctx_field>` has type `OptionRefAny` but its name is
/// either `ctx` (core/layout callbacks: `Callback`, `LayoutCallback`,
/// `VirtualViewCallback`, `ThreadCallback`) or `callable` (every
/// widget callback: `ButtonOnClickCallback`, `CheckBoxOnToggleCallback`, …).
///
/// Returns `None` if the wrapper isn't a known callback wrapper or if
/// no field of type `OptionRefAny` is found.
/// The accessor that hands a firing callback its context: the method on a
/// callback INFO type (`CallbackInfo`, `LayoutCallbackInfo`,
/// `RenderImageCallbackInfo`, `VirtualViewCallbackInfo`) that borrows `self`
/// and returns the `OptionRefAny` the wrapper stored.
///
/// Found by SHAPE, not by name. Four bindings each spelled the method's name
/// out, so renaming it in api.json would have silently stranded every
/// trampoline that needs the context - the failure would be a callback whose
/// model is suddenly `None` at runtime, not a build error. Across the whole
/// API exactly four functions have this shape, and they are exactly those
/// accessors.
pub fn ctx_getter<'a>(
    info_type: &str,
    ir: &'a super::ir::CodegenIR,
) -> Option<&'a super::ir::FunctionDef> {
    use super::ir::ArgRefKind;
    ir.functions_for_class(info_type).find(|f| {
        f.args.len() == 1
            && matches!(f.args[0].ref_kind, ArgRefKind::Ref | ArgRefKind::Ptr)
            // allow-api-name: the context a callback carries IS an OptionRefAny.
            && f.return_type.as_deref() == Some("OptionRefAny")
    })
}

pub fn callback_ctx_field(wrapper: &str, ir: &super::ir::CodegenIR) -> Option<String> {
    let s = ir.find_struct(wrapper)?;
    s.fields
        .iter()
        // allow-api-name: a callback wrapper's context slot IS an OptionRefAny;
        // that is the structural definition this whole module is built on.
        .find(|f| f.type_name.trim() == "OptionRefAny")
        .map(|f| f.name.clone())
}

/// Phase J.2 detector: does this struct `s` have a layout-callback
/// constructor pattern, i.e. a `_default` static factory AND a
/// static factory whose only arg is a LayoutCallback fn-pointer
/// typedef AND returns the owning class? When matched, the binding
/// emits a smart `<class>.create(<host_sam>)` factory that registers
/// the SAM via the host invoker and splices the wrapper struct into
/// the WCO's nested `window_state.layout_callback` field — preserving
/// the host-handle ctx that the raw `_create(rawFnPtr)` path discards.
///
/// Today only `WindowCreateOptions` matches; the predicate is metadata-
/// driven so a future class with the same pattern lights up
/// automatically.
pub fn has_layout_callback_factory(s: &super::ir::StructDef, ir: &super::ir::CodegenIR) -> bool {
    layout_callback_factory_info(s, ir).is_some()
}

/// Metadata for emitting a smart `<class>.create(<host_sam>)` factory.
/// Everything the per-binding emitter needs is derived from the IR
/// scan — no class names, factory names, or field paths are hardcoded
/// in the language emitters.
#[derive(Clone, Debug)]
pub struct LayoutCallbackFactoryInfo {
    /// The owning class name (e.g. `"WindowCreateOptions"`). Same as
    /// `s.name` — surfaced here so the emitter doesn't repeat the
    /// derivation.
    pub class_name: String,
    /// The `_default` factory function's C-ABI name (e.g.
    /// `"AzWindowCreateOptions_default"`). The emitter calls this to
    /// build the empty struct that the callback bytes splice into.
    pub default_c_name: String,
    /// The callback kind wrapper (e.g. `"LayoutCallback"`). Used to
    /// pick the `Az<Wrapper>` ByValue struct + the host-invoker
    /// register method name.
    pub callback_wrapper: String,
    /// Dotted path from the owning class to the embedded callback
    /// field (e.g. `["window_state", "layout_callback"]`). The
    /// emitter joins this with the language's field-access syntax.
    pub field_path: Vec<String>,
    /// Type name of each field along `field_path` (same length).
    /// For path `["window_state", "layout_callback"]`, this is
    /// `["FullWindowState", "LayoutCallback"]` — the type of each
    /// segment as declared in its parent struct. Bindings whose FFI
    /// requires a typed view at each intermediate (e.g. Ruby FFI's
    /// `Native::AzFullWindowState.new(parent[:window_state].to_ptr)`)
    /// read from here; bindings that rely on type inference (C#'s
    /// `var __lvl0 = ...`) can ignore it.
    pub field_types: Vec<String>,
}

/// Like [`has_layout_callback_factory`] but returns the IR-derived
/// metadata needed for per-binding emission. None when the struct
/// doesn't match the pattern.
pub fn layout_callback_factory_info(
    s: &super::ir::StructDef,
    ir: &super::ir::CodegenIR,
) -> Option<LayoutCallbackFactoryInfo> {
    use super::ir::FunctionKind;
    let default_func = ir.functions_for_class(&s.name)
        .find(|f| matches!(f.kind, FunctionKind::Default))?;
    let create_func = ir.functions_for_class(&s.name).find(|f| {
        matches!(
                f.kind,
                FunctionKind::Constructor | FunctionKind::StaticMethod
            )
            && f.args.len() == 1
            && f.args[0].callback_info.as_ref().is_some()
            && f.return_type
                .as_deref()
                .map(|r| r.trim() == s.name)
                .unwrap_or(false)
    })?;
    let callback_wrapper = create_func.args[0]
        .callback_info
        .as_ref()?
        .callback_wrapper_name
        .clone();
    // Find the field in `s` (recursively) whose type matches the
    // callback wrapper struct. The C ABI splices the registered
    // callback bytes into this field; the path tells the emitter
    // where to write.
    let field_path = find_field_of_type(s, &callback_wrapper, ir)?;
    // Walk the path again to recover the declared type of each
    // segment. Required for bindings that need a typed FFI view at
    // each intermediate level (Ruby FFI; potentially Perl/PHP if
    // they ever grow a smart factory).
    let field_types = field_types_along_path(s, &field_path, ir)?;
    Some(LayoutCallbackFactoryInfo {
        class_name: s.name.clone(),
        default_c_name: default_func.c_name.clone(),
        callback_wrapper,
        field_path,
        field_types,
    })
}

/// A callback wrapper's own factory (`Callback::create(cb)`): a static factory of the wrapper
/// whose only argument is the wrapper's own callback typedef and which returns the wrapper.
///
/// A binding smart-wraps it like [`layout_callback_factory_info`]: it registers the host closure
/// and splices the handle into the wrapper's context field, which the raw `create(fnPtr)` leaves
/// empty. The callback field is the struct itself, so `field_path` and `field_types` are empty
/// and `callback_wrapper` is the struct's own name. There is no `_default` factory to call, so
/// `default_c_name` is empty. `None` for a struct that is no callback wrapper or has no such
/// factory.
pub fn self_callback_factory_info(
    s: &super::ir::StructDef,
    ir: &super::ir::CodegenIR,
) -> Option<LayoutCallbackFactoryInfo> {
    use super::ir::FunctionKind;
    let wrapper = s.callback_wrapper_info.as_ref()?;
    ir.functions_for_class(&s.name)
        .find(|f| {
            matches!(
                f.kind,
                FunctionKind::Constructor | FunctionKind::StaticMethod
            ) && f.args.len() == 1
                && f.args[0].callback_info.as_ref().is_some_and(|ci| {
                    ci.callback_typedef_name == wrapper.callback_typedef_name
                        && ci.callback_wrapper_name == s.name
                })
                && f.return_type
                    .as_deref()
                    .is_some_and(|r| r.trim() == s.name)
        })
        .map(|_| LayoutCallbackFactoryInfo {
            class_name: s.name.clone(),
            default_c_name: String::new(),
            callback_wrapper: s.name.clone(),
            field_path: Vec::new(),
            field_types: Vec::new(),
        })
}

/// The element type of a borrowed slice the callee only reads (`U8VecRef`,
/// `TessellatedSvgNodeVecRef`): a `VecRef` struct whose `ptr` is a const pointer. A `VecRefMut`
/// (the callee writes through it) is none, and neither is a slice whose element the API does not
/// name.
///
/// A binding takes such an argument as a native array: it lends the array's memory for the call,
/// or copies the elements into one contiguous buffer when a native element is a handle.
pub fn read_slice_element(ir: &CodegenIR, type_name: &str) -> Option<String> {
    use super::ir::FieldRefKind;
    let element = ir.vecref_element(type_name)?;
    ir.find_struct(type_name.trim())?
        .fields
        .iter()
        .any(|f| f.name == "ptr" && f.ref_kind == FieldRefKind::Ptr)
        .then_some(element)
}

/// Walk `path` from `s` and collect the declared type of each step.
/// Returns `None` if the path is invalid (segment missing or refers
/// to a non-struct intermediate). Length always matches `path.len()`.
fn field_types_along_path(
    s: &super::ir::StructDef,
    path: &[String],
    ir: &super::ir::CodegenIR,
) -> Option<Vec<String>> {
    let mut types = Vec::with_capacity(path.len());
    let mut current = s;
    for (idx, seg) in path.iter().enumerate() {
        let field = current.fields.iter().find(|f| &f.name == seg)?;
        let tn = field.type_name.trim().to_string();
        types.push(tn.clone());
        if idx + 1 < path.len() {
            current = ir.find_struct(&tn)?;
        }
    }
    Some(types)
}

/// Recursively scan `s` for a field whose type is the named struct.
/// Returns the dotted path; None if not found. Used to discover where
/// the smart factory should splice the registered-callback bytes.
fn find_field_of_type(
    s: &super::ir::StructDef,
    target_type: &str,
    ir: &super::ir::CodegenIR,
) -> Option<Vec<String>> {
    for f in &s.fields {
        let tn = f.type_name.trim();
        if tn == target_type {
            return Some(vec![f.name.clone()]);
        }
        if let Some(child) = ir.find_struct(tn) {
            if let Some(sub) = find_field_of_type(child, target_type, ir) {
                let mut path = vec![f.name.clone()];
                path.extend(sub);
                return Some(path);
            }
        }
    }
    None
}

/// Phase J.1 detector: shared across every language binding. If `func`
/// is a `with_on_*(self, data: RefAny, callback: <Wrapper>)` method
/// whose `Wrapper` is a callback wrapper, return `Some((smart,
/// wrapper))` where `smart` is the snake-case sibling method name
/// (`"on_click"` etc.) and `wrapper` is the callback wrapper kind
/// (`"Callback"`, `"ButtonOnClickCallback"`, ...).
///
/// Requires args[2].type_name to match the wrapper struct name (NOT
/// the fn-pointer typedef form). Every `with_*` / `set_*` that takes a
/// callback wrapper struct matches (58 methods on 43 classes as of
/// 2026-09-19); an API entry that exposes only the typedef form
/// (`CheckBoxOnToggleCallbackType` etc.) would need an extra `.cb` field
/// extract bridge and does not match.
pub fn smart_callback_setter_info(func: &super::ir::FunctionDef) -> Option<(String, String)> {
    use super::ir::FunctionKind;
    if !matches!(
        func.kind,
        FunctionKind::Method | FunctionKind::MethodMut | FunctionKind::DeepCopy
    ) {
        return None;
    }
    if func.args.len() != 3 {
        return None;
    }
    // allow-api-name: the host-invoker shape is defined as (self, RefAny data,
    // callback wrapper); the data slot is a RefAny by definition.
    if func.args[1].type_name != "RefAny" {
        return None;
    }
    let cb_info = func.args[2].callback_info.as_ref()?;
    if func.args[2].type_name != cb_info.callback_wrapper_name {
        return None;
    }
    let smart = func.method_name.strip_prefix("with_")?;
    Some((smart.to_string(), cb_info.callback_wrapper_name.clone()))
}

/// The other shape of a callback setter: `<name>(self, <selector>, data: RefAny, callback:
/// <Wrapper>)`, where one argument in front of the data / callback pair says what the callback is
/// for (`Dom::with_callback(self, event: EventFilter, data, callback)`,
/// `Dom::add_callback`, `Toast::with_action(self, label, data, on_action)`).
///
/// [`smart_callback_setter_info`] does not see these (it wants exactly the pair after `self`), and
/// its callers name the sibling after the `with_` they strip. A binding that wants the same
/// shortcut here keeps the name of the method it shortens (`WithCallback<T>(Event, Fn)` next to
/// `WithCallback(Event, Data, Callback)`), because the selector is the only thing the pair is
/// missing. Returns the callback wrapper kind (`"Callback"`, ...).
///
/// The selector is anything but a `RefAny` or a callback (`ThreadPool::create_thread` takes two
/// `RefAny`s in front of its callback and has no selector), and the method returns `Self` or
/// no value, so the sibling can return `Self` as well.
pub fn smart_event_setter_info(func: &super::ir::FunctionDef) -> Option<String> {
    use super::ir::FunctionKind;
    if !matches!(
        func.kind,
        FunctionKind::Method | FunctionKind::MethodMut | FunctionKind::DeepCopy
    ) {
        return None;
    }
    if func.args.len() != 4 {
        return None;
    }
    // allow-api-name: the host-invoker shape is defined as (self, selector, RefAny data,
    // callback wrapper); the data slot is a RefAny by definition.
    if func.args[2].type_name != "RefAny" || func.args[1].type_name == "RefAny" {
        return None;
    }
    if func.args[1].callback_info.is_some() {
        return None;
    }
    if func
        .return_type
        .as_deref()
        .is_some_and(|r| r.trim() != func.class_name)
    {
        return None;
    }
    let cb_info = func.args[3].callback_info.as_ref()?;
    if func.args[3].type_name != cb_info.callback_wrapper_name {
        return None;
    }
    Some(cb_info.callback_wrapper_name.clone())
}

/// The core form of a callback wrapper: the struct a function takes where the engine keeps the
/// callback as a plain address instead of a typed function pointer (`ImageRef::callback`), and the
/// callback wrapper a host function is registered as before it converts into that struct.
#[derive(Clone, Debug)]
pub struct CoreCallbackInfo {
    /// The callback wrapper (a host-invoker kind) the host function is registered as.
    pub wrapper: String,
    /// The C name of the conversion: it takes the wrapper by value and returns the core struct.
    pub to_core: String,
}

/// Is `type_name` the core form of a callback wrapper? It is when a callback wrapper that has a
/// host-invoker kind has a method which takes the wrapper by value (and no other argument) and returns
/// `type_name`, and `type_name` carries a context slot of its own like every callback struct.
///
/// This does not change the callback arguments of the API (`FunctionArg::callback_info` stays as
/// the IR builder sets it): the engine's shadow C API is derived from those, and the core struct
/// has none. A binding that wants a typed form of such an argument registers the wrapper and
/// converts it with the returned function.
pub fn core_callback_info(ir: &CodegenIR, type_name: &str) -> Option<CoreCallbackInfo> {
    use super::ir::{ArgRefKind, FunctionKind};
    let core = type_name.trim();
    let has_context = ir.find_struct(core)?.fields.iter().any(|f| {
        // allow-api-name: the context slot of a callback struct IS an OptionRefAny.
        f.type_name.trim() == "OptionRefAny"
    });
    if !has_context {
        return None;
    }
    host_invoker_kinds(ir).find_map(|cb| {
        let wrapper = wrapper_name(cb);
        if wrapper == core {
            return None;
        }
        ir.functions_for_class(wrapper)
            .find(|f| {
                f.kind == FunctionKind::Method
                    && f.args.len() == 1
                    && f.args[0].ref_kind == ArgRefKind::Owned
                    && f.return_type.as_deref().map(str::trim) == Some(core)
            })
            .map(|f| CoreCallbackInfo {
                wrapper: wrapper.to_string(),
                to_core: f.c_name.clone(),
            })
    })
}

/// [`core_callback_info`] of an argument of an API function: an owned argument that is not the
/// receiver. `None` for every other argument.
pub fn core_callback_arg(
    func: &super::ir::FunctionDef,
    arg: &super::ir::FunctionArg,
    ir: &CodegenIR,
) -> Option<CoreCallbackInfo> {
    if !func.kind.is_api_function()
        || func.is_receiver_arg(arg)
        || arg.ref_kind != super::ir::ArgRefKind::Owned
    {
        return None;
    }
    core_callback_info(ir, &arg.type_name)
}

/// A struct field that holds a callback of a host-invoker kind.
#[derive(Clone, Debug)]
pub struct CallbackFieldInfo {
    /// The callback wrapper the field holds (or the Option of which it holds).
    pub wrapper: String,
    /// The Option mirror type (`None` + `Some(wrapper)`) when the field is an Option of the
    /// wrapper, `None` when the field is the wrapper itself.
    pub option: Option<String>,
}

/// Is a field of type `field_type` a callback wrapper of a host-invoker kind, or an Option of one?
/// Such a field has no value form in a managed language; a setter takes a host function and
/// registers it.
pub fn callback_field_info(ir: &CodegenIR, field_type: &str) -> Option<CallbackFieldInfo> {
    let t = field_type.trim();
    let is_kind = |w: &str| host_invoker_kinds(ir).any(|cb| wrapper_name(cb) == w);
    if is_callback_wrapper(ir, t) && is_kind(t) {
        return Some(CallbackFieldInfo {
            wrapper: t.to_string(),
            option: None,
        });
    }
    let payload = ir.option_payload(t)?.trim();
    (is_callback_wrapper(ir, payload) && is_kind(payload)).then(|| CallbackFieldInfo {
        wrapper: payload.to_string(),
        option: Some(t.to_string()),
    })
}

/// Map a Rust/IR type name to its cdef C-ABI type name.
///
/// Primitives lower to their `<stdint.h>` / `<stdbool.h>` form; non-primitives
/// get the `Az` prefix. The result is what an FFI cdef block (LuaJIT,
/// PHP FFI, koffi, CFFI, …) wants to see for the per-kind invoker
/// pointer-arg signature.
pub fn c_typename(rust_type: &str) -> String {
    match rust_type {
        "u8" => "uint8_t".to_string(),
        "u16" => "uint16_t".to_string(),
        "u32" => "uint32_t".to_string(),
        "u64" => "uint64_t".to_string(),
        "i8" => "int8_t".to_string(),
        "i16" => "int16_t".to_string(),
        "i32" => "int32_t".to_string(),
        "i64" => "int64_t".to_string(),
        "f32" => "float".to_string(),
        "f64" => "double".to_string(),
        "usize" => "size_t".to_string(),
        "isize" => "ssize_t".to_string(),
        "bool" => "bool".to_string(),
        "()" | "void" => "void".to_string(),
        _ => format!("Az{}", rust_type),
    }
}

/// True when the callback typedef returns a non-void value, i.e. the
/// host-side invoker needs an out-pointer for the return.
pub fn has_return(cb: &CallbackTypedefDef) -> bool {
    cb.return_type
        .as_deref()
        .map(|s| s != "void")
        .unwrap_or(false)
}

/// The cdef C-ABI return type name (e.g. `"AzUpdate"`, `"AzStyledDom"`).
/// Returns `None` when the callback returns void.
pub fn return_c_typename(cb: &CallbackTypedefDef) -> Option<String> {
    let rt = cb.return_type.as_deref()?;
    if rt == "void" {
        None
    } else {
        Some(c_typename(rt))
    }
}

/// Real C-ABI byte size (LP64) of a callback kind's RETURN type.
///
/// Managed bindings that write the callback return value back through the
/// invoker's out-pointer (e.g. Perl's `_writeback`) must copy the type's TRUE
/// C struct size — a host record can be larger than the C struct (over-sized
/// tagged-union payload fields), and copying `sizeof(host_record)` bytes
/// overflows the out-pointer and smashes the callback frame.
///
/// Returns `None` for `void`-returning kinds (no writeback). The size is the
/// repr(C) 64-bit layout `azul.h` declares, computed from the IR by
/// [`super::c_layout::type_layout`] - a size table kept by hand drifted
/// (2026-09-19: AzDom 240 -> 280, AzVirtualViewReturn 280 -> 320, truncating
/// every Dom a Perl layout callback returned) and silently fell back to 4
/// bytes for any return type it did not list.
pub fn return_c_size(cb: &CallbackTypedefDef, ir: &super::ir::CodegenIR) -> Option<usize> {
    let rt = cb.return_type.as_deref()?.trim();
    if rt == "void" {
        return None;
    }
    super::c_layout::type_layout(rt, ir).map(|l| l.size)
}

/// A stable name for the i-th positional arg of a callback. Falls back to
/// `_arg{i}` when the IR didn't carry one (rare; some legacy entries had
/// empty names).
pub fn arg_name_or_default(cb: &CallbackTypedefDef, idx: usize) -> String {
    cb.args
        .get(idx)
        .filter(|a| !a.name.is_empty())
        .map(|a| a.name.clone())
        .unwrap_or_else(|| format!("_arg{}", idx))
}

/// Render the C-ABI argument list for one callback kind's invoker, as a
/// comma-separated string suitable for splatting into a `typedef void
/// (*Az<K>Invoker)(<args>);` declaration.
///
/// Layout: `uint64_t` (host handle id), one `const <T>*` per arg (pointer
/// args are libffi-friendly; the static thunk on the Rust side does the
/// by-value plumbing), then a trailing `<R>*` out-param when the callback
/// returns non-void.
pub fn invoker_c_arg_list(cb: &CallbackTypedefDef) -> String {
    let mut parts = vec!["uint64_t".to_string()];
    for arg in &cb.args {
        parts.push(format!("const {}*", c_typename(&arg.type_name)));
    }
    if let Some(ret) = return_c_typename(cb) {
        parts.push(format!("{}*", ret));
    }
    parts.join(", ")
}

/// Emit the host-invoker cdef block for languages with C-syntax FFI
/// parsers (LuaJIT `ffi.cdef`, PHP `FFI::cdef`, koffi `decl`, CFFI free-form
/// declarations). Output is plain C with `/* … */` comments; no
/// preprocessor directives, no `extern "C"`, parseable by every libffi-
/// adjacent host.
///
/// Languages with declarative FFI (ruby-ffi `attach_function`, JNA
/// interface methods, P/Invoke `[DllImport]`) translate these by hand.
///
/// The block is self-contained — it declares `void`-returning functions
/// against pre-existing types (`AzRefAny`, `AzCallback`, `AzCallbackInfo`,
/// …). It must be emitted *after* whatever host-language cdef block
/// declares those types, otherwise the FFI parser will reject the
/// forward references.
pub fn emit_cdef_block(out: &mut String, ir: &CodegenIR) {
    out.push_str("    /* Host-handle releaser — called once per RefAny last-clone drop. */\n");
    out.push_str("    void AzApp_setHostHandleReleaser(void (*)(uint64_t));\n\n");
    out.push_str("    /* User-data RefAny on top of the host-handle path: one shared\n");
    out.push_str("       lifetime story for both callback registration and refany_create. */\n");
    out.push_str("    AzRefAny AzRefAny_newHostHandle(uint64_t);\n");
    out.push_str("    void AzRefAny_newHostHandleByref(uint64_t, AzRefAny*);\n");
    out.push_str("    uint64_t AzRefAny_getHostHandle(const AzRefAny*);\n\n");
    out.push_str("    /* Generic invoker fallback — fires when no per-kind invoker is\n");
    out.push_str("       registered. Useful for hosts that want one dispatch site for\n");
    out.push_str("       every kind, or for user-defined custom kinds shipped via a\n");
    out.push_str("       small downstream `impl_managed_callback!` whose host hasn't\n");
    out.push_str("       wired a per-kind setter. Args are an array of pointers (one\n");
    out.push_str("       per by-value frame arg, in declared order). */\n");
    out.push_str("    void AzApp_setGenericInvoker(\n");
    out.push_str(
        "        void (*)(uint64_t, const char*, const void* const*, size_t, void*));\n\n",
    );
    out.push_str("    /* Per-kind invoker setters + pointer-arg signatures. The return\n");
    out.push_str("       value is an *out-parameter* so libffi-style runtimes (which\n");
    out.push_str("       can't return aggregates > 8 bytes from callbacks) handle every\n");
    out.push_str("       kind uniformly. */\n");
    for cb in host_invoker_kinds(ir) {
        let wrapper = wrapper_name(cb);
        let arg_list = invoker_c_arg_list(cb);
        out.push_str(&format!(
            "    typedef void (*Az{w}Invoker)({args});\n",
            w = wrapper,
            args = arg_list
        ));
        out.push_str(&format!(
            "    void AzApp_set{w}Invoker(Az{w}Invoker);\n",
            w = wrapper
        ));
        out.push_str(&format!(
            "    Az{w} Az{w}_createFromHostHandle(uint64_t);\n",
            w = wrapper
        ));
        // Out-pointer twin for FFIs that cannot receive a struct by value
        // (purego, cffi-lua); exported by every `impl_managed_callback!` site.
        out.push_str(&format!(
            "    void Az{w}_createFromHostHandleByref(uint64_t, Az{w}*);\n",
            w = wrapper
        ));
    }
}

/// Convenience: each callback arg's `(name, c_type_with_pointer)` pair,
/// suitable for splatting into a function-signature emitter. Pointer
/// args: every callback arg in the host invoker is passed by pointer
/// (this is the libffi-friendly convention; the static thunk on the
/// Rust side does the by-value plumbing).
pub fn invoker_arg_pairs(cb: &CallbackTypedefDef) -> Vec<(String, String)> {
    cb.args
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let nm = if a.name.is_empty() {
                format!("_arg{}", i)
            } else {
                a.name.clone()
            };
            let ty = format!("const {}*", c_typename(&a.type_name));
            (nm, ty)
        })
        .collect()
}

/// CamelCase → snake_case (e.g. `"VirtualViewCallback"` →
/// `"virtual_view_callback"`). Adapters whose host language uses
/// snake_case identifiers (Ruby, Python, CFFI hyphen-case) call this on
/// wrapper names to derive consistent symbol names.
pub fn to_snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i != 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// CamelCase → kebab-case (e.g. `"VirtualViewCallback"` →
/// `"virtual-view-callback"`). Used by Common Lisp / Scheme adapters.
pub fn to_kebab_case(name: &str) -> String {
    to_snake_case(name).replace('_', "-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snake_case_handles_camel_and_acronyms() {
        assert_eq!(to_snake_case("Callback"), "callback");
        assert_eq!(to_snake_case("LayoutCallback"), "layout_callback");
        assert_eq!(
            to_snake_case("VirtualViewCallback"),
            "virtual_view_callback"
        );
    }

    #[test]
    fn kebab_case_replaces_underscores() {
        assert_eq!(to_kebab_case("LayoutCallback"), "layout-callback");
    }

    #[test]
    fn c_typename_maps_primitives() {
        assert_eq!(c_typename("u32"), "uint32_t");
        assert_eq!(c_typename("usize"), "size_t");
        assert_eq!(c_typename("f64"), "double");
        assert_eq!(c_typename("bool"), "bool");
        assert_eq!(c_typename("()"), "void");
        assert_eq!(c_typename("void"), "void");
    }

    #[test]
    fn c_typename_prefixes_user_types() {
        assert_eq!(c_typename("Update"), "AzUpdate");
        assert_eq!(c_typename("RefAny"), "AzRefAny");
    }
}

// ============================================================================
// Application-object factory (`App.create(model, layoutFn)` + `app.run(opts)`)
// ============================================================================

/// IR-derived description of the "application object" pattern that the
/// managed guides expose as `App.create(model, layoutFn)` followed by
/// `app.run(windowOptions)`:
///
/// * a class `S` with a constructor taking exactly `[Owned RefAny, Owned C]`
///   (in either order) where `C` has a `_default` factory
///   (`AzApp_create(AzRefAny, AzAppConfig)`);
/// * at least one method of `S` taking, by value, a struct `W` that matches
///   [`layout_callback_factory_info`] (`AzApp_run(&App, WindowCreateOptions)`,
///   `AzApp_addWindow(...)`).
///
/// A binding uses it to emit a typed `create<T>(data, fn)` that registers
/// the layout callback once, keeps its bytes in the wrapper, and splices them
/// into `W.<field_path>` inside every window-taking method (only when the
/// caller's options still carry the default/no-op callback, so an explicit
/// `W.create(fn)` keeps winning). Nothing here names `App`, `AppConfig` or
/// `WindowCreateOptions`: the shape is matched structurally, so a second
/// class of the same shape would get the same treatment.
#[derive(Clone, Debug)]
pub struct AppFactoryInfo {
    /// The application class (e.g. `"App"`).
    pub class_name: String,
    /// Its 2-arg constructor's C name (e.g. `"AzApp_create"`).
    pub create_c_name: String,
    /// Index (0-based, in `create`'s arg list) of the `RefAny` model arg.
    pub data_arg_index: usize,
    /// Index of the config arg and its IR type name (e.g. `"AppConfig"`).
    pub config_arg_index: usize,
    pub config_type: String,
    /// The config type's `_default` factory (e.g. `"AzAppConfig_default"`).
    pub config_default_c_name: String,
    /// Every method of `class_name` that takes a window-options struct by
    /// value: `(method c_name, index of that arg, factory info of its type)`.
    /// Non-empty by construction.
    pub window_methods: Vec<(String, usize, LayoutCallbackFactoryInfo)>,
}

/// See [`AppFactoryInfo`]. `None` when the IR has no class of that shape.
pub fn app_factory_info(ir: &CodegenIR) -> Option<AppFactoryInfo> {
    use super::ir::{ArgRefKind, FunctionKind, TypeCategory};
    let is_refany = |t: &str| {
        ir.find_struct(t.trim())
            .is_some_and(|s| matches!(s.category, TypeCategory::RefAny))
    };
    let default_of = |t: &str| {
        ir.functions_for_class(t.trim())
            .find(|f| matches!(f.kind, FunctionKind::Default))
            .map(|f| f.c_name.clone())
    };
    ir.functions
        .iter()
        .filter(|f| {
            matches!(f.kind, FunctionKind::Constructor | FunctionKind::StaticMethod)
                && f.args.len() == 2
                && f.args.iter().all(|a| matches!(a.ref_kind, ArgRefKind::Owned))
                && f.return_type.as_deref().map(str::trim) == Some(f.class_name.as_str())
        })
        .find_map(|create| {
            let data_arg_index = create.args.iter().position(|a| is_refany(&a.type_name))?;
            let config_arg_index = 1 - data_arg_index;
            let config_type = create.args[config_arg_index].type_name.trim().to_string();
            if is_refany(&config_type) {
                return None;
            }
            let config_default_c_name = default_of(&config_type)?;
            let window_methods: Vec<(String, usize, LayoutCallbackFactoryInfo)> = ir
                .functions
                .iter()
                .filter(|m| {
                    m.class_name == create.class_name
                        && matches!(m.kind, FunctionKind::Method | FunctionKind::MethodMut)
                })
                .filter_map(|m| {
                    let hits: Vec<(usize, LayoutCallbackFactoryInfo)> = m
                        .args
                        .iter()
                        .enumerate()
                        .filter_map(|(i, a)| {
                            if !matches!(a.ref_kind, ArgRefKind::Owned) {
                                return None;
                            }
                            let s = ir.find_struct(a.type_name.trim())?;
                            layout_callback_factory_info(s, ir).map(|info| (i, info))
                        })
                        .collect();
                    match hits.as_slice() {
                        [(i, info)] => Some((m.c_name.clone(), *i, info.clone())),
                        _ => None,
                    }
                })
                .collect();
            if window_methods.is_empty() {
                return None;
            }
            Some(AppFactoryInfo {
                class_name: create.class_name.clone(),
                create_c_name: create.c_name.clone(),
                data_arg_index,
                config_arg_index,
                config_type,
                config_default_c_name,
                window_methods,
            })
        })
}
