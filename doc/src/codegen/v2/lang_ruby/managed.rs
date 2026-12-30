//! Ruby-side runtime helpers emitted into `azul.rb`.
//!
//! Mirrors `lang_lua::managed`: at module load we register one
//! `FFI::Function` closure per supported callback kind plus a single
//! shared releaser. Per-callback registration goes through a Ruby
//! id→callable hash (`@_ruby_handles`); the framework's RefAny
//! destructor calls back through `AzApp_setHostHandleReleaser` to drop
//! the entry when the last clone goes away.
//!
//! ## What `_register_callback` produces
//!
//! `Azul._register_callback(kind, callable)` builds the matching
//! `Az<Kind>` wrapper struct via libazul's `_createFromHostHandle`
//! constructor and returns it as a Ruby `FFI::Struct`. The wrapper
//! emitter passes that struct directly to whatever `attach_function`
//! takes a `Callback` / `LayoutCallback` / `VirtualViewCallback` arg.
//!
//! ## RefAny ownership model
//!
//! `Azul::RefAny.wrap(value)` returns an `Azul::RefAny` *wrapper* whose
//! finalizer owns exactly one refcount (`AzRefAny_delete`). Every C call
//! that takes a `RefAny` by value receives a *clone* (`AzRefAny_clone`,
//! see `wrappers.rs`), so Ruby's reference and libazul's reference are
//! independent: the same wrapped value can be handed to any number of
//! callbacks, and the host-handle releaser fires exactly once, when the
//! last clone anywhere is dropped.
//!
//! ## Why FFI::Function works where Lua needed a libffi pointer-arg type
//!
//! ruby-ffi always allocates libffi closures with all-pointer-args at
//! the C boundary; the same restriction we worked around in LuaJIT FFI
//! exists in ruby-ffi too. The host invoker we register on Ruby's side
//! has *only* pointer args (and an out-pointer for the return value),
//! which is what the static thunk in libazul calls.
//!
//! ## Hand-declared core exports
//!
//! `AzApp_setHostHandleReleaser`, `AzRefAny_newHostHandle`,
//! `AzRefAny_getHostHandle`, `AzApp_set<Kind>Invoker` and
//! `Az<Kind>_createFromHostHandle` are `#[no_mangle]` exports of
//! `core/src/host_invoker.rs` (and its `impl_managed_callback!` macro),
//! not api.json functions, so they are not in `azul.h`. The signatures
//! below mirror that file; only the type prefix and the kind list are
//! IR-derived.

use std::collections::BTreeSet;

use super::{
    super::{
        config::CodegenConfig,
        generator::CodeBuilder,
        ir::{ArgRefKind, CallbackTypedefDef, CodegenIR, FunctionArg, FunctionKind, TypeCategory},
        managed_host_invoker::{has_return, host_invoker_kinds, wrapper_name},
    },
    functions::ruby_attach_name,
    types::ruby_const_name,
};

/// True when `arg`'s (unprefixed) IR type is the struct the IR classifies
/// as [`TypeCategory::RefAny`]. Used for both function args and callback
/// typedef args (they share [`FunctionArg`]). No name-string matching.
/// The attached name of the RefAny class's deep copy (`az_ref_any_clone`).
fn refany_clone_rb(ir: &CodegenIR) -> String {
    ir.structs
        .iter()
        .find(|s| s.category == TypeCategory::RefAny)
        .and_then(|s| {
            ir.functions_for_class(&s.name)
                .find(|f| f.kind == FunctionKind::DeepCopy)
        })
        .map(|f| super::functions::ruby_attach_name(&f.c_name))
        .unwrap_or_default()
}

/// Is `name` the type-erased handle class (by IR category)?
pub(crate) fn is_refany_type_name(name: &str, ir: &CodegenIR) -> bool {
    ir.find_struct(name.trim())
        .is_some_and(|s| s.category == TypeCategory::RefAny)
}

pub(crate) fn is_refany_arg(arg: &FunctionArg, ir: &CodegenIR) -> bool {
    ir.find_struct(arg.type_name.trim())
        .map(|s| s.category == TypeCategory::RefAny)
        .unwrap_or(false)
}

/// The unprefixed name of the IR's `TypeCategory::RefAny` struct
/// (`"RefAny"` in today's api.json — looked up, not assumed).
pub(crate) fn refany_struct_name(ir: &CodegenIR) -> Option<&str> {
    ir.structs
        .iter()
        .find(|s| s.category == TypeCategory::RefAny)
        .map(|s| s.name.as_str())
}

/// The unprefixed name of the IR's `TypeCategory::String` struct — the one
/// type `_az_string` knows how to build. Looked up, never assumed.
pub(crate) fn string_struct_name(ir: &CodegenIR) -> Option<&str> {
    ir.structs
        .iter()
        .find(|s| s.category == TypeCategory::String)
        .map(|s| s.name.as_str())
}

/// Emit Ruby code that registers the host-invoker plumbing and
/// `Azul._register_callback`. Inserted at the bottom of `module Azul`,
/// after the Native sub-module is fully wired up but before user-facing
/// wrapper classes use the helpers.
pub fn emit_managed_module(builder: &mut CodeBuilder, ir: &CodegenIR, config: &CodegenConfig) {
    let Some(refany) = refany_struct_name(ir) else {
        builder.line("# (no TypeCategory::RefAny struct in the IR — host-invoker helpers skipped)");
        return;
    };
    let refany_prefixed = config.apply_prefix(refany);
    // C-export owner of the invoker setters / releaser. These are
    // `#[no_mangle]` exports of core/src/host_invoker.rs, not api.json
    // functions: the symbol is spelled `AzApp_...` in that file whatever
    // api.json calls its application class, so the literal here IS the
    // symbol, not a decision keyed on an API name.
    //
    // allow-api-name: core/src/host_invoker.rs hard-codes `AzApp_setHostHandleReleaser`
    let app_prefixed = config.apply_prefix("App");

    builder.line("# ============================================================");
    builder.line("# Managed-FFI runtime helpers (host-invoker pattern)");
    builder.line("# ============================================================");
    builder.line("# libazul exports per supported callback kind:");
    builder.line("#   * a static thunk (the `cb` field of the callback wrapper),");
    builder.line("#   * Az<Kind>_createFromHostHandle(u64) -> Az<Kind> constructor,");
    builder.line("#   * AzApp_set<Kind>Invoker(fn) setter.");
    builder.line("#");
    builder.line("# We register one FFI::Function per kind at module load (these have");
    builder.line("# *pointer-arg* signatures which ruby-ffi handles fine — by-value");
    builder.line("# plumbing happens inside libazul's static thunk).");
    builder.blank();

    // Native module: attach_function for the host-invoker C-ABI exports.
    // These are core exports (not api.json), so their Ruby names are
    // derived from the C symbol through the same converter the
    // api.json attaches use.
    let releaser_sym = format!("{}_setHostHandleReleaser", app_prefixed);
    let new_handle_sym = format!("{}_newHostHandle", refany_prefixed);
    let get_handle_sym = format!("{}_getHostHandle", refany_prefixed);
    let releaser_rb = ruby_attach_name(&releaser_sym);
    let new_handle_rb = ruby_attach_name(&new_handle_sym);
    let get_handle_rb = ruby_attach_name(&get_handle_sym);

    builder.line("module Native");
    builder.indent();
    builder.line("# --- Host-invoker C-ABI exports (core/src/host_invoker.rs) ---");
    // `blocking: true` everywhere, same rule as functions.rs (no per-symbol
    // exemptions to reason about).
    builder.line(&format!(
        "attach_function :{}, :{}, [:pointer], :void, blocking: true",
        releaser_rb, releaser_sym
    ));
    builder.line(&format!(
        "attach_function :{}, :{}, [:uint64], {}.by_value, blocking: true",
        new_handle_rb, new_handle_sym, refany_prefixed
    ));
    builder.line(&format!(
        "attach_function :{}, :{}, [:pointer], :uint64, blocking: true",
        get_handle_rb, get_handle_sym
    ));
    for cb in host_invoker_kinds(ir) {
        emit_native_attach_for_kind(builder, cb, &app_prefixed, config);
    }
    builder.dedent();
    builder.line("end # module Native (host-invoker exports)");
    builder.blank();

    // Module-level state: id→callable + pin storage. Only ever touched
    // while holding the GVL: wrapper methods run on Ruby threads and the
    // releaser / invokers are ruby-ffi callbacks, which ruby-ffi
    // re-enters with the GVL held (marshalling foreign-thread calls to a
    // Ruby thread), so a plain Hash needs no lock.
    builder.line("@_ruby_handles    = {}");
    builder.line("@_next_handle_id  = 0");
    builder.line("@_live_pins       = []");
    builder.blank();

    builder.line("def self._alloc_handle(callable)");
    builder.indent();
    builder.line("@_next_handle_id += 1");
    builder.line("id = @_next_handle_id");
    builder.line("@_ruby_handles[id] = callable");
    builder.line("id");
    builder.dedent();
    builder.line("end");
    builder.blank();

    // Mark a wrapper instance as consumed: undefine its finalizer and
    // null `@ptr`. Used by consuming builder methods (`with_*`) and any
    // static factory that takes a wrapper by value (`App.create(data,
    // app_config)` moves app_config into the C call). Without this,
    // the wrapper's `ObjectSpace`-defined finalizer fires later and
    // calls `<Type>_delete` on memory the C side has already moved
    // out — a double free. Calling this on a non-wrapper value (raw
    // FFI::Struct, primitive, nil) is a no-op. The wrapper emitter never
    // emits it for RefAny args (passed as clones) or Ruby Strings
    // (copied by `_az_string`).
    //
    // A borrowed view (a field getter's result, see `_view`) is never
    // consumed: it owns nothing, `_own` moved a deep copy of it, and its
    // owner still holds the field.
    builder.line("def self._consume(val)");
    builder.indent();
    builder.line("return unless val.respond_to?(:ptr) && val.respond_to?(:instance_variable_set)");
    builder.line("return if val.instance_variable_defined?(:@az_owner)");
    builder.line("begin");
    builder.indent();
    builder.line("ObjectSpace.undefine_finalizer(val)");
    builder.dedent();
    builder.line("rescue StandardError");
    builder.line("end");
    builder.line("val.instance_variable_set(:@ptr, nil)");
    builder.dedent();
    builder.line("end");
    builder.blank();

    emit_field_access_helpers(builder, ir, config);

    // Auto-AzString conversion: codegen emits Azul._az_string(x) for
    // every wrapper-method arg whose IR type is the string class and
    // whose ref_kind is Owned. Accepts a plain Ruby string and returns an
    // AzString::ByValue FFI struct. Also passes through values that are
    // already AzString structs / raw pointers / wrapper instances, so the
    // helper is idempotent across the wrapper layer's call paths.
    //
    // The conversion needs the one export that builds the string class
    // from a raw byte buffer — `(*const u8, usize) -> <string class>`.
    // Four exports share that signature (UTF-8, lossy UTF-8, UTF-16 LE
    // and UTF-16 BE) and nothing structural separates them, so the
    // preferred one is named and the shape match is the fallback.
    let string_class = string_struct_name(ir);
    let byte_buffer_ctors: Vec<_> = ir
        .functions
        .iter()
        .filter(|f| {
            Some(f.class_name.as_str()) == string_class
                && f.return_type.as_deref().map(str::trim) == string_class
                && f.args.len() == 2
                && matches!(f.args[0].ref_kind, ArgRefKind::Ptr)
                && f.args[0].type_name.trim() == "u8"
                && f.args[1].type_name.trim() == "usize"
        })
        .collect();
    let string_from_utf8 = byte_buffer_ctors
        .iter()
        // The four byte-buffer constructors are structurally identical.
        // allow-api-name: only this api.json name says which decodes plain UTF-8
        .find(|f| f.method_name == "from_utf8")
        .or_else(|| byte_buffer_ctors.first())
        .map(|f| ruby_attach_name(&f.c_name));
    builder.line("# Auto-AzString-conversion helper.");
    builder.line("# Wrapper methods route every Owned `String` arg through this so");
    builder
        .line("# user code can pass plain Ruby strings directly (Dom.create_p_with_text(\"hi\")).");
    builder.line("# The bytes are COPIED into an owned AzString; the Ruby String is untouched.");
    builder.line("def self._az_string(val)");
    builder.indent();
    builder.line("return val if val.is_a?(FFI::Struct) || val.is_a?(FFI::Pointer)");
    // A wrapper is MOVED (the wrapper emitter `_consume`s it after the
    // call); a field view moves a deep copy.
    builder.line("return _own(val) if val.respond_to?(:ptr)");
    match string_from_utf8 {
        Some(from_utf8) => {
            builder.line("bytes = val.to_s.encode(Encoding::UTF_8).bytes");
            builder.line("buf = FFI::MemoryPointer.new(:uint8, bytes.size)");
            builder.line("buf.write_array_of_uint8(bytes) if bytes.size > 0");
            builder.line(&format!("Native.{}(buf, bytes.size)", from_utf8));
        }
        None => {
            // No string class in the IR, or no byte-buffer constructor for
            // it: there is nothing to convert to, so hand the value back
            // rather than call a symbol libazul does not export.
            builder.line("# The IR exports no byte-buffer string constructor.");
            builder.line("val");
        }
    }
    builder.dedent();
    builder.line("end");
    builder.blank();

    // CC-4: recursive opts-hash applier. Each wrapper class's
    // `with(opts)` instance method routes through this helper to
    // assign nested fields of the underlying FFI::Struct in place:
    //   `window.with(window_state: { title: 'Hello World' })`.
    // A Hash value recurses into the nested struct; a Ruby String becomes
    // a fresh AzString; a wrapper is MOVED in (`_own`, then `_consume`);
    // anything else is written as-is. A field whose type owns heap memory
    // has its old value released first (`FIELD_DELETE`), after the new
    // value was checked to fit - never overwritten without a release, never
    // released and then left holding freed memory.
    builder.line("def self._apply_opts(struct, opts)");
    builder.indent();
    builder.line("opts.each do |key, value|");
    builder.indent();
    builder.line("key = key.to_sym");
    builder.line("if value.is_a?(::Hash)");
    builder.indent();
    builder.line("_apply_opts(struct[key], value)");
    builder.line("next");
    builder.dedent();
    builder.line("end");
    builder.line("ftype = struct.class.layout[key].type");
    builder.line("sc = ftype.respond_to?(:struct_class) ? ftype.struct_class : nil");
    builder.line("del = sc && FIELD_DELETE[sc.name.to_s.split('::').last]");
    // Fully-qualified ::String references Ruby's built-in String —
    // inside `module Azul` the bare `String` would resolve to the
    // codegen-emitted `Azul::String` wrapper class instead and the
    // is_a? check would silently return false for Ruby string
    // literals.
    builder.line("nv = value.is_a?(::String) ? _az_string(value) : _own(value)");
    builder.line("if sc && !nv.is_a?(sc)");
    builder.indent();
    builder.line("raise TypeError, \"Azul.with: #{key} expects #{sc.name}, got #{value.class}\"");
    builder.dedent();
    builder.line("end");
    builder.line("Native.send(del, struct[key]) if del");
    builder.line("struct[key] = nv");
    builder.line("_consume(value) if del");
    builder.dedent();
    builder.line("end");
    builder.dedent();
    builder.line("end");
    builder.blank();

    // Releaser: clears the hash entry. Pinned for process lifetime.
    //
    // It runs no user code, but it is still a Ruby closure libazul calls
    // across the FFI: an Interrupt or a NoMemoryError arriving here would
    // unwind into Rust exactly like a raising callback would. Same rule,
    // same guard — and it has no `CallbackInfo` to log through.
    builder.line("releaser = FFI::Function.new(:void, [:uint64]) do |id|");
    builder.indent();
    builder.line("begin");
    builder.indent();
    builder.line("@_ruby_handles.delete(id)");
    builder.dedent();
    builder.line("rescue Exception => e");
    builder.indent();
    builder.line("$stderr.puts \"azul: host-handle releaser raised #{e.class}: #{e.message}\"");
    builder.dedent();
    builder.line("end");
    builder.dedent();
    builder.line("end");
    builder.line("@_live_pins << releaser");
    builder.line(&format!("Native.{}(releaser)", releaser_rb));
    builder.blank();

    // Per-kind invoker registration. The classes a callback argument can
    // arrive as are the ones `wrappers::emit_wrappers` emits.
    builder.line("# --- Per-kind invoker registrations ---");
    let wrapper_names = super::wrappers::ruby_wrapper_names(ir, config);
    for cb in host_invoker_kinds(ir) {
        emit_invoker_registration(builder, cb, ir, config, &wrapper_names, &app_prefixed, refany);
    }
    builder.blank();

    // _register_callback dispatch table.
    builder.line("# Wrapper-emitted methods call this to wrap a Ruby callable into");
    builder.line("# the matching callback wrapper struct. Returns an FFI::Struct.");
    builder.line("def self._register_callback(kind, callable)");
    builder.indent();
    builder.line("return nil if callable.nil?");
    builder.line("unless callable.respond_to?(:call)");
    builder.indent();
    builder.line(
        "raise ArgumentError, \"Azul._register_callback: expected callable, got \
         #{callable.class}\"",
    );
    builder.dedent();
    builder.line("end");
    builder.line("id = _alloc_handle(callable)");
    builder.line("case kind");
    for cb in host_invoker_kinds(ir) {
        let wrapper = wrapper_name(cb);
        builder.line(&format!("when '{}'", wrapper));
        builder.indent();
        builder.line(&format!(
            "Native.{}(id)",
            ruby_attach_name(&create_from_host_handle_sym(wrapper, config))
        ));
        builder.dedent();
    }
    builder.line("else");
    builder.indent();
    builder.line("raise ArgumentError, \"Azul._register_callback: unknown kind #{kind.inspect}\"");
    builder.dedent();
    builder.line("end");
    builder.dedent();
    builder.line("end");
    builder.blank();

    // RefAny user-data helpers. The class is reopened (with `initialize`
    // + the finalizer) by the wrapper emitter later in the same file;
    // nothing here runs before the whole file has loaded.
    builder.line("# --- RefAny user-data helpers ---");
    builder.line(&format!("class {}", refany));
    builder.indent();
    builder.line("# Wrap an arbitrary Ruby value in a RefAny handle. Idempotent:");
    builder.line(&format!("#   * an Azul::{} wrapper is returned as-is;", refany));
    builder.line(&format!(
        "#   * a raw Native::{} struct is adopted (the wrapper takes over its refcount);",
        refany_prefixed
    ));
    builder.line("#   * anything else is stored in `@_ruby_handles` and referenced by a fresh");
    builder.line("#     host-handle RefAny. The releaser clears the entry when the LAST clone");
    builder.line("#     (Ruby's or libazul's) is dropped.");
    builder.line("# The wrapper's finalizer owns Ruby's refcount; every C call that takes a");
    builder.line("# RefAny by value receives a clone, so one wrapped value may be handed to");
    builder.line("# any number of callbacks.");
    builder.line("def self.wrap(value)");
    builder.indent();
    builder.line(&format!("return value if value.is_a?(Azul::{})", refany));
    builder.line(&format!(
        "return Azul::{}.new(value) if value.is_a?(Azul::Native::{})",
        refany, refany_prefixed
    ));
    builder.line("id = Azul._alloc_handle(value)");
    builder.line(&format!(
        "Azul::{}.new(Azul::Native.{}(id))",
        refany, new_handle_rb
    ));
    builder.dedent();
    builder.line("end");
    builder.blank();
    builder.line("# Recover the Ruby value previously wrapped via `wrap`. Accepts the");
    builder.line(&format!(
        "# Azul::{} wrapper, a Native::{} struct or a raw pointer (the host",
        refany, refany_prefixed
    ));
    builder.line("# invokers pass `*const RefAny`). Returns nil when the RefAny is not a");
    builder.line("# host handle (created from Rust/C) or the wrapper was consumed.");
    builder.line("def self.unwrap(refany)");
    builder.indent();
    builder.line(&format!("refany = refany.ptr if refany.is_a?(Azul::{})", refany));
    builder.line("return nil if refany.nil?");
    builder.line(&format!("id = Azul::Native.{}(refany)", get_handle_rb));
    builder.line("return nil if id == 0");
    builder.line("Azul.instance_variable_get(:@_ruby_handles)[id]");
    builder.dedent();
    builder.line("end");
    builder.dedent();
    builder.line(&format!("end # class {} (user-data helpers)", refany));
    builder.blank();
}

/// `Az<Kind>_createFromHostHandle` — the per-kind constructor exported
/// by `impl_managed_callback!`.
fn create_from_host_handle_sym(wrapper: &str, config: &CodegenConfig) -> String {
    format!("{}_createFromHostHandle", config.apply_prefix(wrapper))
}

/// `AzApp_set<Kind>Invoker` — the per-kind invoker setter exported by
/// `impl_managed_callback!`.
fn set_invoker_sym(wrapper: &str, app_prefixed: &str) -> String {
    format!("{}_set{}Invoker", app_prefixed, wrapper)
}

fn emit_native_attach_for_kind(
    builder: &mut CodeBuilder,
    cb: &CallbackTypedefDef,
    app_prefixed: &str,
    config: &CodegenConfig,
) {
    let wrapper = wrapper_name(cb);
    let setter = set_invoker_sym(wrapper, app_prefixed);
    let ctor = create_from_host_handle_sym(wrapper, config);
    builder.line(&format!("attach_function :{},", ruby_attach_name(&setter)));
    builder.indent();
    builder.line(&format!(":{}, [:pointer], :void, blocking: true", setter));
    builder.dedent();
    builder.line(&format!("attach_function :{},", ruby_attach_name(&ctor)));
    builder.indent();
    builder.line(&format!(
        ":{}, [:uint64], {}.by_value, blocking: true",
        ctor,
        config.apply_prefix(wrapper)
    ));
    builder.dedent();
}

/// The diagnostic channel one callback kind can reach from inside its own
/// invoker: an argument whose type declares `log(<level enum>, <string>)`
/// as an instance method.
///
/// Found structurally, from the argument's IR *type* — never from the
/// argument's name and never from a list of kinds — so a second info type
/// that grows a log method lights this up on its own. A kind with no such
/// argument (a timer or thread callback) has `$stderr` and nothing else.
struct LogSink {
    /// Index into the invoker's pointer arguments.
    arg_index: usize,
    /// The Ruby `attach_function` name of the `log` export.
    attach: String,
    /// Ruby expression for the most severe level the enum offers.
    level: String,
}

fn callback_log_sink(
    cb: &CallbackTypedefDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Option<LogSink> {
    let is_string = |t: &str| {
        ir.find_struct(t.trim())
            .is_some_and(|s| s.category == TypeCategory::String)
    };
    for (i, arg) in cb.args.iter().enumerate() {
        let ty = arg.type_name.trim();
        let Some(f) = ir.functions_for_class(ty).find(|f| {
            matches!(f.kind, FunctionKind::Method | FunctionKind::MethodMut)
                // (receiver, level, message)
                && f.args.len() == 3
                && is_string(&f.args[2].type_name)
                // api.json flags no capability as "the diagnostic channel", and
                // the shape alone (an enum plus a string) also matches ordinary
                // methods, so this one entry point has to be named. Everything
                // around it is derived. Mirrors lang_pascal's mismatch_logger.
                // allow-api-name: the diagnostic channel's api.json name
                && f.method_name == "log"
        }) else {
            continue;
        };
        let level_ty = f.args[1].type_name.trim();
        let Some(level_enum) = ir.find_enum(level_ty) else {
            continue;
        };
        if level_enum.is_union || level_enum.variants.is_empty() {
            continue;
        }
        // A failed callback is an error; a level enum that does not spell it
        // that way falls back to its first (most severe) variant.
        let variant = level_enum
            .variants
            .iter()
            .find(|v| v.name == "Error")
            .unwrap_or(&level_enum.variants[0]);
        return Some(LogSink {
            arg_index: i,
            attach: ruby_attach_name(&f.c_name),
            level: format!(
                "Native::{}::{}",
                config.apply_prefix(level_ty),
                ruby_const_name(&variant.name)
            ),
        });
    }
    None
}

/// The last-resort report: the message plus the top of the Ruby backtrace.
/// Used by a kind whose arguments cannot log, and when the log sink itself
/// fails. Expects `_msg` and the rescued `e` to be in scope.
fn emit_stderr_report(builder: &mut CodeBuilder) {
    builder.line("$stderr.puts _msg");
    builder.line("_bt = e.backtrace&.first(5)");
    builder.line("$stderr.puts _bt if _bt");
}

/// The Ruby expression that hands argument `i` of a callback to the user's
/// callable as the wrapper object of its type (`state.checked`,
/// `setup.with_http_client(...)`), where the invoker received a raw
/// `FFI::Pointer`.
///
/// The engine's thunk owns every argument and drops it when the invoker
/// returns, so the callable gets one of two things, by what the type can do:
///
/// - a type with a deep copy (`<Type>_clone`) arrives as a clone the
///   callable owns: it can keep it, or move it into a consuming call
///   (`setup.with_http_client(...)`) whose result it returns, and the clone's
///   finalizer frees what is left;
/// - any other type arrives as a view of the engine's memory (`Azul._borrow`:
///   no finalizer, no memory freed), valid for the call only.
fn callback_arg_wrapper(ty: &str, i: usize, ir: &CodegenIR, config: &CodegenConfig) -> String {
    let clone = ir
        .functions
        .iter()
        .find(|f| f.class_name == ty && f.kind == FunctionKind::DeepCopy);
    match clone {
        Some(f) => format!(
            "Azul::{ty}.new(Native.{}(ptr_args[{i}]))",
            ruby_attach_name(&f.c_name)
        ),
        None => format!(
            "Azul._borrow(Azul::{ty}, Native::{}, ptr_args[{i}])",
            config.apply_prefix(ty)
        ),
    }
}

/// The `FFI::Pointer` reader of a scalar callback argument (a tab index, a
/// choice index), which the invoker receives as a `const T*` like every other
/// argument; `None` for any other type.
fn scalar_reader(type_name: &str) -> Option<&'static str> {
    match type_name {
        "bool" => Some("read_uint8.positive?"),
        "u8" => Some("read_uint8"),
        "i8" => Some("read_int8"),
        "u16" => Some("read_uint16"),
        "i16" => Some("read_int16"),
        "u32" => Some("read_uint32"),
        "i32" => Some("read_int32"),
        "u64" | "usize" => Some("read_uint64"),
        "i64" | "isize" => Some("read_int64"),
        "f32" => Some("read_float"),
        "f64" => Some("read_double"),
        _ => None,
    }
}

/// Writes what the user's callable answered (`ret`) into `out_ptr`, when it is the type the engine
/// waits for. `out_ptr` has room for that type and no more: an answer of another type (a
/// `VirtualViewReturn` where a `Dom` belongs) would write past its end. Such an answer raises, and
/// the `rescue` around it reports it; `nil` writes nothing. Both leave the kind's own fallback.
fn emit_answer(
    builder: &mut CodeBuilder,
    cb: &CallbackTypedefDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    let answer = cb.return_type.as_deref().unwrap_or_default();
    if ir.find_enum(answer).is_some_and(|e| !e.is_union) {
        builder.line("if ret.is_a?(Integer)");
        builder.indent();
        builder.line("out_ptr.write_int32(ret)");
    } else {
        let native = format!("Native::{}", config.apply_prefix(answer));
        builder.line("# The struct itself, or the wrapper object around it: libazul owns its");
        builder.line("# memory from here on, so the wrapper is marked as moved out.");
        builder.line("_wrapped = ret.respond_to?(:ptr) && ret.ptr.respond_to?(:to_ptr)");
        builder.line("_raw = _wrapped ? ret.ptr : ret");
        builder.line(&format!("if _raw.is_a?({native})"));
        builder.indent();
        builder.line(&format!(
            "out_ptr.write_bytes(_raw.to_ptr.read_bytes({native}.size))"
        ));
        builder.line("Azul._consume(ret) if _wrapped");
    }
    builder.dedent();
    builder.line("elsif !ret.nil?");
    builder.indent();
    builder.line(&format!(
        "raise TypeError, \"{} must return {answer}, not #{{ret.class}}\"",
        wrapper_name(cb)
    ));
    builder.dedent();
    builder.line("end");
}

fn emit_invoker_registration(
    builder: &mut CodeBuilder,
    cb: &CallbackTypedefDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    wrapper_names: &BTreeSet<String>,
    app_prefixed: &str,
    refany: &str,
) {
    let wrapper = wrapper_name(cb);
    // Ruby local-variable name for the pinned FFI::Function.
    let invoker_var = format!("{}_invoker", ruby_attach_name(wrapper));
    let setter_rb = ruby_attach_name(&set_invoker_sym(wrapper, app_prefixed));

    // ruby-ffi FFI::Function: takes ret_type, [arg_types...], block.
    // The arg list mirrors the core macro's `$invoker_ty`: handle id
    // (u64) + one pointer per argument + ALWAYS one trailing out-pointer
    // (`out: *mut $ret`, passed even when `$ret = ()` so the macro stays
    // homogeneous — core/src/host_invoker.rs). Declaring it for void
    // kinds keeps the closure's arity identical to what the thunk calls.
    let mut arg_types: Vec<&str> = vec![":uint64"];
    for _ in &cb.args {
        arg_types.push(":pointer");
    }
    arg_types.push(":pointer");
    let cb_has_return = has_return(cb);

    builder.line(&format!("# {} invoker", wrapper));
    builder.line(&format!(
        "{} = FFI::Function.new(:void, [{}]) do |*args|",
        invoker_var,
        arg_types.join(", ")
    ));
    builder.indent();
    builder.line("id = args[0]");
    builder.line("fn = @_ruby_handles[id]");
    builder.line("next if fn.nil?");
    let user_arg_count = cb.args.len();
    builder.line(&format!(
        "ptr_args = args[1, {}] # pointer args, by reference",
        user_arg_count
    ));
    if cb_has_return {
        builder.line("out_ptr  = args.last");
    }
    builder.line("begin");
    builder.indent();
    builder.line("unwrapped_args = []");
    for (i, arg) in cb.args.iter().enumerate() {
        if is_refany_arg(arg, ir) && i > 0 {
            // A RefAny after the data (a resume callback's result) may hold a
            // value libazul made: the callback then gets an owned RefAny (a
            // clone), which the `<Type>.downcast` functions take.
            builder.line(&format!(
                "unwrapped_args << (Azul::{r}.unwrap(ptr_args[{i}]) || Azul::{r}.new(Native.{c}(ptr_args[{i}])))",
                r = refany,
                i = i,
                c = refany_clone_rb(ir)
            ));
        } else if is_refany_arg(arg, ir) {
            builder.line(&format!(
                "unwrapped_args << Azul::{}.unwrap(ptr_args[{}])",
                refany, i
            ));
        } else if wrapper_names.contains(arg.type_name.trim()) {
            builder.line(&format!(
                "unwrapped_args << {}",
                callback_arg_wrapper(arg.type_name.trim(), i, ir, config)
            ));
        } else if let Some(reader) = scalar_reader(arg.type_name.trim()) {
            builder.line(&format!("unwrapped_args << ptr_args[{}].{}", i, reader));
        } else {
            builder.line(&format!("unwrapped_args << ptr_args[{}]", i));
        }
    }
    if cb_has_return {
        builder.line("ret = fn.call(*unwrapped_args)");
        emit_answer(builder, cb, ir, config);
    } else {
        builder.line("fn.call(*unwrapped_args)");
    }
    builder.dedent();

    // Nothing the user's callable (or the RefAny downcast in front of it)
    // raises may leave this block. A Ruby exception unwinding out of an FFI
    // closure and through Rust frames is undefined behaviour, not merely a
    // crash — hence `Exception`, not `StandardError`: a NoMemoryError or an
    // Interrupt arriving mid-callback crosses the same boundary.
    //
    // The fallback needs no code here. `impl_managed_callback!`
    // (core/src/host_invoker.rs) pre-fills `out` with `HostOut::unwritten()`
    // and answers with the kind's own `$default` when the host wrote
    // nothing, so *leaving out_ptr untouched is* returning the fallback —
    // and it cannot leak, because the sentinel owns nothing.
    builder.line("rescue Exception => e");
    builder.indent();
    builder.line("# Never unwind into Rust: an exception crossing an FFI callback");
    builder.line("# boundary is undefined behaviour. out_ptr stays untouched, which is");
    builder.line("# how the engine's thunk hands the kind's own fallback back.");
    builder.line(&format!(
        "_msg = \"azul: {} raised #{{e.class}}: #{{e.message}}\"",
        wrapper
    ));
    match callback_log_sink(cb, ir, config) {
        Some(sink) => {
            // Through the app's log sink, so the failure reaches wherever
            // the application sends its logs (and therefore Grafana)
            // instead of only a terminal nobody is reading.
            builder.line("begin");
            builder.indent();
            builder.line(&format!(
                "Native.{}(ptr_args[{}], {}, Azul._az_string(_msg))",
                sink.attach, sink.arg_index, sink.level
            ));
            builder.dedent();
            builder.line("rescue Exception");
            builder.indent();
            builder.line("# The log sink itself failed; stderr is all that is left.");
            emit_stderr_report(builder);
            builder.dedent();
            builder.line("end");
        }
        None => {
            builder.line("# This kind carries no argument that can log.");
            emit_stderr_report(builder);
        }
    }
    builder.dedent();
    builder.line("end");
    builder.dedent();
    builder.line("end");
    builder.line(&format!("@_live_pins << {}", invoker_var));
    builder.line(&format!("Native.{}({})", setter_rb, invoker_var));
    builder.blank();
}

/// The runtime half of the field accessors (`wrappers::emit_field_accessors`)
/// and of every by-value move:
///
/// - `_fields(obj)`: the FFI::Struct a wrapper reads and writes, refusing a
///   moved-out wrapper - or a view whose owner (at any depth) was moved;
/// - `_view(cls, owner, key)`: a wrapper of class `cls` over the `key` field
///   of `owner`, sharing its memory (so `opts.window_state.title = 'x'`
///   reaches `opts`). Built with `allocate`, so it never gets a finalizer:
///   the memory is borrowed and the owner frees it. It keeps the owner
///   alive through `@az_owner`;
/// - `_own(val)`: the struct to MOVE into a by-value slot (a C argument or
///   a field). A wrapper hands over its own struct (the caller then
///   `_consume`s it); a view hands over a deep copy (`clone`), or a byte
///   copy when its type owns no heap memory, so the owner keeps its field;
///   any other value passes through;
/// - `_read_string(s)`: the UTF-8 text of an AzString struct, decoded
///   without consuming or freeing it;
/// - `FIELD_DELETE`: FFI struct name -> its `_delete` attach, for every
///   type that owns heap memory (`_apply_opts` releases a field's old value
///   with it).
fn emit_field_access_helpers(builder: &mut CodeBuilder, ir: &CodegenIR, config: &CodegenConfig) {
    builder.line("# The FFI::Struct behind a wrapper or a field view; refuses moved-out values.");
    builder.line("def self._fields(obj)");
    builder.indent();
    builder.line("owner = obj.instance_variable_get(:@az_owner)");
    builder.line("_fields(owner) unless owner.nil?");
    builder.line("p = obj.ptr");
    builder.line("raise ArgumentError, \"#{obj.class}: this value was moved\" if p.nil?");
    builder.line("p");
    builder.dedent();
    builder.line("end");
    builder.blank();

    builder.line("# A live view of the `key` field of `owner`: writes reach `owner`. Borrowed");
    builder.line("# memory: no finalizer (allocate skips initialize); `.clone` copies it out.");
    builder.line("def self._view(cls, owner, key)");
    builder.indent();
    builder.line("v = cls.allocate");
    builder.line("v.instance_variable_set(:@ptr, _fields(owner)[key])");
    builder.line("v.instance_variable_set(:@az_owner, owner)");
    builder.line("v");
    builder.dedent();
    builder.line("end");
    builder.blank();

    builder.line("# A wrapper over memory the engine owns (an argument of a callback, valid");
    builder.line("# for the call only): no finalizer (allocate skips initialize), no memory freed.");
    builder.line("def self._borrow(cls, struct_class, pointer)");
    builder.indent();
    builder.line("v = cls.allocate");
    builder.line("v.instance_variable_set(:@ptr, struct_class.new(pointer))");
    builder.line("v");
    builder.dedent();
    builder.line("end");
    builder.blank();

    builder.line("# The native Option for a parameter or a field: nil is None, an Option");
    builder.line("# struct is moved in as it is, anything else becomes the Some of `map`'s");
    builder.line("# result (`_az_string` for text, `_own` for a wrapper).");
    builder.line("def self._opt_in(opt_class, none_fn, some_fn, value, map)");
    builder.indent();
    builder.line("return Native.send(none_fn) if value.nil?");
    builder.line("return _own(value) if value.is_a?(opt_class) || (value.respond_to?(:ptr) && value.ptr.is_a?(opt_class))");
    builder.line("Native.send(some_fn, map.call(value))");
    builder.dedent();
    builder.line("end");
    builder.blank();

    builder.line("# A list for a borrowed slice parameter: the `{ ptr, len }` view of a native copy");
    builder.line("# of the items (`kind` is the FFI type of a number, or the struct class of a");
    builder.line("# wrapper item, which the caller keeps). The view holds the copy, so it lives");
    builder.line("# as long as the view does. A ready-made view passes as it is.");
    builder.line("def self._slice_in(klass, kind, items)");
    builder.indent();
    builder.line("return _own(items) unless items.is_a?(::Array)");
    builder.line("if kind.is_a?(::Symbol)");
    builder.indent();
    builder.line("buf = FFI::MemoryPointer.new(kind, [items.size, 1].max)");
    builder.line("buf.public_send('write_array_of_' + kind.to_s, items) unless items.empty?");
    builder.dedent();
    builder.line("else");
    builder.indent();
    builder.line("size = kind.size");
    builder.line("buf = FFI::MemoryPointer.new(size, [items.size, 1].max)");
    builder.line("items.each_with_index do |x, i|");
    builder.indent();
    builder.line("raw = x.respond_to?(:ptr) ? x.ptr : x");
    builder.line("raise ArgumentError, 'an item of the list was moved' if raw.nil?");
    builder.line("buf.put_bytes(i * size, raw.to_ptr.read_bytes(size))");
    builder.dedent();
    builder.line("end");
    builder.dedent();
    builder.line("end");
    builder.line("view = klass.new");
    builder.line("view[:ptr] = buf");
    builder.line("view[:len] = items.size");
    builder.line("view.instance_variable_set(:@items, buf)");
    builder.line("view");
    builder.dedent();
    builder.line("end");
    builder.blank();

    builder.line("# The struct to MOVE into a by-value slot. A field view moves a deep copy");
    builder.line("# (its owner keeps the field); the caller `_consume`s a moved wrapper.");
    builder.line("def self._own(val)");
    builder.indent();
    builder.line("return val unless val.respond_to?(:ptr)");
    builder.line("p = val.ptr");
    builder.line("raise ArgumentError, \"#{val.class}: this value was moved\" if p.nil?");
    builder.line("return p unless val.instance_variable_defined?(:@az_owner)");
    builder.line("_fields(val)");
    builder.line("if val.class.instance_method(:clone).owner == val.class");
    builder.indent();
    builder.line("c = val.clone");
    builder.line("begin");
    builder.indent();
    builder.line("ObjectSpace.undefine_finalizer(c)");
    builder.dedent();
    builder.line("rescue StandardError");
    builder.line("end");
    builder.line("return c.ptr");
    builder.dedent();
    builder.line("end");
    builder.line("if val.class.respond_to?(:finalize)");
    builder.indent();
    builder.line(
        "raise ArgumentError, \"#{val.class}: a field view has no deep copy; pass a fresh value\"",
    );
    builder.dedent();
    builder.line("end");
    builder.line("copy = p.class.new");
    builder.line("copy.pointer.put_bytes(0, p.pointer.get_bytes(0, p.class.size))");
    builder.line("copy");
    builder.dedent();
    builder.line("end");
    builder.blank();

    // The String class's single field (`vec`), spelled as the FFI layout
    // spells it; its U8Vec has the `ptr` / `len` fields every Vec has.
    let vec_field = string_struct_name(ir)
        .and_then(|n| ir.find_struct(n))
        .and_then(|s| s.fields.first())
        .map(|f| super::types::ruby_field_name(&f.name))
        .unwrap_or_else(|| "vec".to_string());
    builder.line("# The text of an AzString struct, decoded; the struct is not consumed.");
    builder.line("def self._read_string(s)");
    builder.indent();
    builder.line(&format!("vec = s[:{}]", vec_field));
    builder.line("p = vec[:ptr]");
    builder.line("n = vec[:len]");
    builder.line("return '' if p.nil? || p.null? || n.zero?");
    builder.line("p.read_bytes(n).force_encoding('UTF-8')");
    builder.dedent();
    builder.line("end");
    builder.blank();

    builder.line("# FFI struct name -> `_delete` attach of every type that owns heap memory.");
    builder.line("FIELD_DELETE = {");
    builder.indent();
    let mut seen = std::collections::BTreeSet::new();
    for f in ir.functions.iter().filter(|f| f.kind == FunctionKind::Delete) {
        if !seen.insert(f.class_name.clone()) {
            continue;
        }
        builder.line(&format!(
            "'{}' => :{},",
            config.apply_prefix(&f.class_name),
            ruby_attach_name(&f.c_name)
        ));
    }
    builder.dedent();
    builder.line("}.freeze");
    builder.blank();
}
