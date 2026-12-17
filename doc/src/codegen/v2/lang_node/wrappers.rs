//! ES6 wrapper-class emission.
//!
//! For every IR struct that has a corresponding `<TypeName>_delete`
//! C function we emit a `class TypeName` that:
//!
//! - Holds the koffi-decoded struct value (or raw FFI pointer) in `_ptr`.
//! - Registers a `FinalizationRegistry` callback so the underlying native resource is released when
//!   the JS wrapper is GC'd.
//! - Exposes every non-trait method as an instance/static method that dispatches through the `lib`
//!   object. Method names are the lowerCamel form of the api.json key — the same derivation
//!   `ir_builder` uses for the C suffix (`create_p_with_text` → `createPWithText` ↔
//!   `AzDom_createPWithText`), so the JS surface reads like the C header without the prefix.
//! - Implements `[Symbol.for('nodejs.util.inspect.custom')]` so `console.log(obj)` produces `App {
//!   ptr: 0x... }` rather than leaking internals.
//!
//! Tagged-union enums get the same treatment plus per-variant
//! predicates (`isVariantName()`) that compare against the registered
//! tag enum constant. So do the monomorphized generic aliases
//! (`CaretColorValue = CssPropertyValue<CaretColor>`) - they are real C
//! unions with their own exported derives, they just live in
//! `ir.type_aliases` instead of `ir.enums` (see [`emit_alias_wrapper`]).
//!
//! ## The derives
//!
//! Every wrapped type also gets whatever of `equals` / `hash` /
//! `compare` / `partialCompare` / `toString` / `clone` / `delete` /
//! `createDefault` libazul exports for it ([`emit_value_semantics`],
//! [`emit_debug_to_string`]). Each one is a call into the C export, so
//! ordering, hashing and formatting give the answer Rust gives; none of
//! that logic is reimplemented in JS, where it would compare koffi
//! padding and miss everything behind a `ptr` field.
//!
//! ## Ownership rules (all derived from the IR, no per-type cases)
//!
//! - A method whose receiver is `self` by value (`ArgRefKind::Owned`) consumes the wrapper: after
//!   the call it is unregistered from its FinalizationRegistry and `_ptr` is nulled, whatever the
//!   return type (`Dom.withChild(...) -> Dom`, `Button.dom() -> Dom`, `App.run(...)`).
//! - A by-value (`Owned`) wrapper-typed argument is consumed the same way (`_consume`). `RefAny`
//!   args are exempt: they are *created* from the user's JS value (`refanyCreate`), the user's
//!   object is never a wrapper.
//! - A `&mut self` receiver is bound as `_Inout_ T *` (see `functions.rs`) so koffi copies the
//!   struct back into `_ptr` after the call; void mutators return `this` for chaining
//!   (`body.addChild(a).addChild(b)`).
//! - A by-value return whose type has a wrapper class is wrapped (`new Dom(_ret)`); the caller owns
//!   it. Option/Result returns are unwrapped inline (see `emit_node_option_result_body`).
//! - Fields ([`emit_field_accessors`]): a scalar reads/writes in place, a string decodes on read,
//!   a struct / union reads as a VIEW (`_fieldView`) that writes through to the parent, so
//!   `opts.windowState.title = 'x'` changes `opts`. Every non-scalar write (setter or
//!   `with(opts)`) goes through `_setField`: the field's old value is released with its
//!   `_delete`, then the new value is moved in (wrapper consumed). A view moved into a call by
//!   value hands over a deep copy (`_moveArg`), never the parent's bytes.
//!
//! ## Values and lists as arguments
//!
//! A plain-data struct without a `create` of its own (`SvgPoint`, `SvgLine`) gets
//! `static create(field, ...)`, which takes the field values in declaration order
//! ([`emit_node_memberwise`]); a struct that owns heap memory and is only its fields
//! (`ListViewRow`) gets the same `create`, which takes the wrappers it is given over. A
//! monomorphized struct alias (`PhysicalSizeU32`) gets the same `get` / `set` pairs as a struct, so
//! `size.width` reads the field. A borrowed slice parameter (`TessellatedSvgNode.fromNodes`, the
//! `tag` of `ImageRef.nullImage`) takes a JS array: `_sliceIn` encodes the items into a buffer that
//! lives as long as the `{ ptr, len }` view of it does, and a ready-made view passes as it is.
//!
//! ## FinalizationRegistry caveat
//!
//! `FinalizationRegistry` callbacks are best-effort: the spec does
//! not guarantee they run before process exit. For native resources
//! that *must* be freed in a specific order (e.g. an `App` that owns
//! its child windows) callers should still call `.delete()`
//! explicitly. The registry exists as a safety net, not as a
//! deterministic destructor.
//!
//! ## Skipped categories
//!
//! See the `mod.rs` doc-comment for the list and the reason for each.
//! A skipped type is still registered with koffi and still declared in
//! the FFI layer: `azul.__lib` reaches it, it just has no class.

use super::{
    super::{
        generator::CodeBuilder,
        ir::{
            ArgRefKind, CodegenIR, EnumDef, EnumVariantKind, FieldDef, FieldRefKind, FunctionArg,
            FunctionDef, FunctionKind, MonomorphizedKind, MonomorphizedTypeDef, StructDef,
            TypeAliasDef, TypeCategory,
        },
        managed_host_invoker::{
            is_callback_wrapper, layout_callback_factory_info, smart_callback_setter_info,
            LayoutCallbackFactoryInfo,
        },
    },
    ffi_type_name, is_refany_type, js_arg_name, js_method_name, map_type_to_koffi,
    sanitize_export_name,
    sanitize_js_identifier, string_struct,
};

// ============================================================================
// Public entry point
// ============================================================================

pub fn generate_wrappers(b: &mut CodeBuilder, ir: &CodegenIR) {
    b.line("// ----------------------------------------------------------------------------");
    b.line("// One FinalizationRegistry per disposable type. Each registry calls the");
    b.line("// matching `<Type>_delete` C function on garbage collection. Registries");
    b.line("// are keyed by the type's C name to keep the symbol lookup local.");
    b.line("// ----------------------------------------------------------------------------");
    b.blank();
    b.line("function makeRegistry(deleteFn) {");
    b.indent();
    b.line("// Skip registry creation entirely on runtimes that lack it (very old");
    b.line("// Node). The user pays only the missing-cleanup cost.");
    b.line("if (typeof FinalizationRegistry === 'undefined') {");
    b.indent();
    b.line("return { register() {}, unregister() {} };");
    b.dedent();
    b.line("}");
    b.line("return new FinalizationRegistry((ptr) => {");
    b.indent();
    b.line("try { deleteFn(ptr); } catch (_e) { /* native cleanup is best-effort */ }");
    b.dedent();
    b.line("});");
    b.dedent();
    b.line("}");
    b.blank();

    // Mark a wrapper instance as consumed: unregister from its class's
    // FinalizationRegistry and null out `_ptr`. Used for by-value
    // wrapper args and by-value receivers. The C side just moved this
    // struct's internal heap pointers into a new owner; if we let the
    // registry's finalizer fire later it would call `<Type>_delete` on
    // the now-transferred pointers — a double free. Calling this with a
    // non-wrapper value (primitive, plain koffi struct value, undefined)
    // is a no-op.
    // A field VIEW (see `_fieldView`) owns nothing: what crossed was a
    // deep copy (`_moveArg`), so the view stays valid and is left alone.
    b.line("// Mark a wrapper instance as moved into the C side: its finalizer must");
    b.line("// never run on the transferred bytes. No-op for non-wrapper values and");
    b.line("// for field views (what moved was a deep copy, see `_moveArg`).");
    b.line("function _consume(val) {");
    b.indent();
    b.line("if (val && typeof val === 'object' && val._view === true) return;");
    b.line("if (val && typeof val === 'object' && val.constructor &&");
    b.indent();
    b.line("typeof val.constructor._registry !== 'undefined') {");
    b.dedent();
    b.indent();
    b.line("val.constructor._registry.unregister(val);");
    b.line("val._ptr = null;");
    b.dedent();
    b.line("}");
    b.dedent();
    b.line("}");
    b.blank();

    // The value a by-value (moving) parameter receives. An owned wrapper
    // hands over its own bytes (the caller then `_consume`s it). A field
    // view's bytes belong to the parent struct, so moving them would leave
    // the parent holding freed pointers (double free): it hands over a
    // deep copy instead, or refuses if the type cannot be deep-copied.
    b.raw(
        r#"// The value a by-value (moving) parameter receives: an owned wrapper's own
// bytes (the caller `_consume`s it afterwards), a DEEP COPY of a field view
// (its bytes stay with the parent struct), any other value unchanged.
function _moveArg(v) {
    if (v && typeof v === 'object' && v._ptr !== undefined) {
        if (v._view === true) {
            // A type without `_delete` owns no heap: its bytes are a plain copy.
            if (typeof v.constructor._registry === 'undefined') return v._ptr;
            if (typeof v.constructor._cloneRaw !== 'function') {
                throw new TypeError(`azul: ${v.constructor.name} cannot be copied out of the struct field it views; pass an owned value`);
            }
            return v.constructor._cloneRaw(v._ptr);
        }
        return v._ptr;
    }
    return v;
}

// The native Option for a parameter or a field: `null` / `undefined` is
// None, an Option wrapper is moved in as it is, anything else becomes the
// Some of `map(v)` (`_azString` for text, `_moveArg` for a wrapper).
function _optIn(cls, ffi, v, map) {
    if (v === null || v === undefined) return lib[ffi + '_none']();
    if (cls && v instanceof cls) return _moveArg(v);
    return lib[ffi + '_some'](map(v));
}

// Takes a native Option apart: `null` for None, `wrap(payload)` for Some.
// `wrap` copies what it keeps, so the option is released afterwards.
function _optTake(raw, del, wrap) {
    if (raw == null || raw.Some.tag === 0) {
        if (raw != null && del) del(raw);
        return null;
    }
    const v = wrap(raw.Some.payload);
    if (del) del(raw);
    return v;
}

function _identity(v) {
    return v;
}

// A borrowed slice parameter (`TessellatedSvgNode.fromNodes([a, b])`, the
// `tag` bytes of `ImageRef.nullImage`) takes a list: its `{ ptr, len }` view
// points at a buffer that holds the items and lives as long as the view does.
// A wrapper item is encoded by its own bytes and stays with the caller. A
// ready-made view passes as it is.
function _sliceIn(v, ffi) {
    if (!Array.isArray(v)) return _moveArg(v);
    const rt = azulFFI.koffi;
    if (!rt) throw new TypeError('azul: a list for a slice parameter needs the koffi runtime');
    const size = rt.sizeof(ffi);
    const block = Buffer.alloc(Math.max(v.length, 1) * size);
    for (let i = 0; i < v.length; i++) {
        const item = v[i];
        rt.encode(block, i * size, ffi, item && item._ptr !== undefined ? item._ptr : item);
    }
    return { ptr: block, len: v.length };
}

// A RefAny argument after a callback's data, such as a resume callback's
// result: the JS value it was made from, or - a value libazul made - an owned
// RefAny (a clone) that the matching `<Type>.downcast` takes.
function _refanyArg(ptr) {
    const v = _refanyFromPtr(ptr);
    if (v !== null) return v;
    return new RefAny(lib.AzRefAny_clone(ptr));
}

// A callback argument other than the data, as the wrapper object of its
// type (`state.checked`, `setup.withHttpClient(...)`). libazul's thunk owns
// the argument and drops it when the invoker returns, so the callback gets
// a type with a deep copy (`_cloneRaw`) as an owned clone, which it may keep
// or move into a consuming call, and any other type as a view (see
// `_fieldView`) of a copy of its bytes, which owns no bytes and is valid for
// the call. A runtime that cannot read a struct out of native memory
// (bun:ffi without koffi) hands the raw pointer over.
function _callbackArg(cls, ffi, ptr) {
    if (typeof azulFFI.readStruct !== 'function') return ptr;
    const value = azulFFI.readStruct(ptr, ffi);
    if (typeof cls._cloneRaw === 'function') return new cls(cls._cloneRaw(value));
    const view = Object.create(cls.prototype);
    Object.defineProperty(view, '_view', { value: true });
    Object.defineProperty(view, '_ptr', { get() { return value; }, set(_v) {} });
    return view;
}

// A scalar callback argument (the index of a tab click or of a dropdown
// choice): the number or boolean read out of the native `const T*` the
// invoker receives, a BigInt only when it does not fit a safe integer. A
// runtime that cannot read native memory hands the raw pointer over.
function _scalarArg(ptr, ffi) {
    if (typeof azulFFI.readStruct !== 'function') return ptr;
    const value = azulFFI.readStruct(ptr, ffi);
    if (typeof value !== 'bigint') return value;
    const n = Number(value);
    return Number.isSafeInteger(n) ? n : value;
}

// A view of the struct field `parent._ptr[field]`, as an instance of `cls`.
// Reads and writes go to the parent's field in place (so
// `opts.windowState.title = 'x'` changes `opts`); `_ptr` is looked up on
// every access, so the view follows the parent after a C call rewrote it.
// It owns nothing: no finalizer, `delete()` is a no-op, and moving it into
// a call moves a deep copy (`_moveArg`). It keeps the parent alive; using it
// after the parent was deleted or consumed is an error.
function _fieldView(cls, parent, field) {
    const view = Object.create(cls.prototype);
    Object.defineProperty(view, '_view', { value: true });
    Object.defineProperty(view, '_ptr', {
        get() {
            const p = parent._ptr;
            return p == null ? null : p[field];
        },
        set(_v) { /* a view never gives up or replaces the parent's field */ },
    });
    return view;
}

"#,
    );

    // Auto-AzString-conversion helper. Wrapper methods route Owned
    // `String` args through this so user code can pass plain JS
    // strings directly (`Dom.createPWithText("hi")`). Pass-through for
    // already-AzString values (existing koffi objects or wrapper
    // instances with `_ptr`). Pure type-driven; no method-name allow-
    // list (the codegen detects `TypeCategory::String` + Owned in
    // `render_call_args`).
    b.line("// Auto-AzString-conversion helper. Wrapper methods route Owned");
    b.line("// `String` args through this so plain JS strings work directly.");
    b.line("// `globalThis.String` avoids colliding with the wrapper class");
    b.line("// `String` emitted in this module's local scope.");
    b.line("function _azString(val) {");
    b.indent();
    b.line("if (val == null) return val;");
    b.line("if (typeof val === 'object') {");
    b.indent();
    b.line("if (val._ptr !== undefined) return val._ptr;");
    b.line("return val;");
    b.dedent();
    b.line("}");
    b.line("const buf = Buffer.from(globalThis.String(val), 'utf8');");
    b.line("return lib.AzString_fromUtf8(buf, buf.length);");
    b.dedent();
    b.line("}");
    b.blank();

    emit_az_string_decode(b, ir);

    // Recursive opts-object applier. Each struct wrapper's `with(opts)`
    // instance method routes through this helper to assign nested
    // fields of the underlying koffi struct. Keys are accepted in the
    // C field spelling (`window_state`) or its lowerCamel form
    // (`windowState`); unknown keys throw instead of being silently
    // dropped. Plain `{}` literals recurse into the nested struct
    // field; everything else is stored by `_setField`, the same setter
    // the field accessors use: it RELEASES the field's old value (its
    // `<T>_delete`, from the `_FIELDS` type table) and MOVES the new one
    // in (a JS string becomes a fresh AzString, a wrapper is consumed, a
    // field view is deep-copied). It used to copy a wrapper's `_ptr`
    // without consuming it (both the wrapper's finalizer and the struct
    // freed the same heap: double free) and overwrote the old value
    // without releasing it (leak).
    emit_field_type_table(b, ir);
    let string_ffi = string_struct(ir)
        .map(|s| ffi_type_name(&s.name))
        .unwrap_or_else(|| "AzString".to_string());
    b.line("// lowerCamel -> snake_case for `with({ windowState: ... })` keys.");
    b.line("function _snakeKey(key) {");
    b.indent();
    b.line("return key.replace(/[A-Z]/g, (c) => '_' + c.toLowerCase());");
    b.dedent();
    b.line("}");
    b.blank();
    b.raw(&format!(
        r#"// Store `value` into the koffi struct field `struct[field]`, whose C type is
// `type` (undefined for a scalar). The field's OLD value is released first
// (`<type>_delete`, when the type has one), then the new value is MOVED in:
// a JS string becomes a fresh AzString, the payload of an Option field becomes
// its Some (`_OPTIONS`), a wrapper is consumed (its finalizer
// disarmed), a field view is deep-copied. A plain object literal is applied
// field by field into the existing value instead (`_applyOpts`).
function _setField(struct, field, type, value, path) {{
    if (typeof value === 'object' && value !== null && value._ptr === undefined
        && Object.getPrototypeOf(value) === Object.prototype) {{
        _applyOpts(struct[field], value, path + '.' + field, type);
        return;
    }}
    let nv;
    const opt = type !== undefined ? _OPTIONS[type] : undefined;
    if (opt !== undefined && opt[0] !== null && !(value instanceof opt[0]())) {{
        nv = _optIn(opt[0](), type, value, opt[1]);
    }} else if (typeof value === 'string') {{
        if (type !== undefined && type !== '{string}') {{
            throw new TypeError(`azul: ${{path}}: field ${{field}} is a ${{type}}, not a string`);
        }}
        nv = _azString(value);
    }} else {{
        nv = _moveArg(value);
    }}
    const del = type !== undefined ? lib[type + '_delete'] : undefined;
    if (typeof del === 'function' && struct[field] != null) del(struct[field]);
    struct[field] = nv;
    _consume(value);
}}

// Recursive opts-object applier. Routed through every struct wrapper's
// `with(opts)` method below. `type` is the C type of `struct` (keys the
// `_FIELDS` table); `path` is only used for error messages.
function _applyOpts(struct, opts, path, type) {{
    if (opts == null) return;
    if (struct == null || typeof struct !== 'object') {{
        throw new TypeError(`azul: ${{path}} is not a struct value; cannot assign options into it`);
    }}
    const fields = type !== undefined ? _FIELDS[type] : undefined;
    for (const key of Object.keys(opts)) {{
        const value = opts[key];
        if (value === null || value === undefined) continue;
        const field = (key in struct) ? key : _snakeKey(key);
        if (!(field in struct)) {{
            throw new TypeError(`azul: unknown field '${{key}}' on ${{path}} (fields: ${{Object.keys(struct).join(', ')}})`);
        }}
        _setField(struct, field, fields !== undefined ? fields[field] : undefined, value, path);
    }}
}}

"#,
        string = string_ffi
    ));

    b.line("// ----------------------------------------------------------------------------");
    b.line("// Wrapper classes (one per disposable struct / tagged-union enum).");
    b.line("// ----------------------------------------------------------------------------");
    b.blank();

    for s in &ir.structs {
        if !should_emit_struct(s) {
            continue;
        }
        emit_struct_wrapper(b, ir, s);
    }
    for e in &ir.enums {
        if !should_emit_enum(e) {
            continue;
        }
        emit_enum_wrapper(b, ir, e);
    }
    // Monomorphized generic aliases last: they are registered with koffi
    // in the same topological pass as structs and enums, and nothing in a
    // class body is evaluated before the module finishes loading, so the
    // declaration order between wrapper classes does not matter.
    for ta in &ir.type_aliases {
        if !should_emit_alias(ta, ir) {
            continue;
        }
        let Some(mono) = ta.monomorphized_def.as_ref() else {
            continue;
        };
        emit_alias_wrapper(b, ir, ta, mono);
    }
}

/// `_azStringDecode(az)`: decode a koffi-decoded `AzString` value into a JS
/// string. Field names come from the IR (`String { vec: U8Vec { ptr, len,
/// .. } }`), and the byte copy goes through the runtime adapter's
/// `readBytes`, so the same helper serves Node/koffi, Bun and Deno.
fn emit_az_string_decode(b: &mut CodeBuilder, ir: &CodegenIR) {
    let (vec_field, ptr_field, len_field) = string_layout(ir).unwrap_or_else(|| {
        ("vec".to_string(), "ptr".to_string(), "len".to_string())
    });
    b.line("// Decode an AzString value (koffi-decoded struct) into a JS string.");
    b.line("// Does not free the AzString; callers that own it delete it afterwards.");
    b.line("function _azStringDecode(az) {");
    b.indent();
    b.line("if (az == null) return '';");
    b.line(&format!("const v = az.{};", vec_field));
    b.line("if (v == null) return '';");
    b.line(&format!("const len = Number(v.{});", len_field));
    b.line(&format!("if (len <= 0 || v.{} == null) return '';", ptr_field));
    b.line(&format!(
        "return new TextDecoder().decode(azulFFI.readBytes(v.{}, len));",
        ptr_field
    ));
    b.dedent();
    b.line("}");
    b.blank();
}

/// `(vec_field, ptr_field, len_field)` of the IR's `String` struct.
fn string_layout(ir: &CodegenIR) -> Option<(String, String, String)> {
    let s = string_struct(ir)?;
    let vec_field = s.fields.first()?;
    let vec = ir.find_struct(vec_field.type_name.trim())?;
    let ptr = vec.fields.first()?;
    let len = vec.fields.get(1)?;
    Some((vec_field.name.clone(), ptr.name.clone(), len.name.clone()))
}

// ============================================================================
// Public filters (also called from mod.rs::emit_exports)
// ============================================================================

pub fn should_emit_struct(s: &StructDef) -> bool {
    if !s.generic_params.is_empty() {
        return false;
    }
    // `Boxed` is NOT excluded. `is_boxed_object` says the payload lives
    // behind a heap pointer, not that the type is plumbing: `GlContextPtr`
    // (the whole OpenGL surface), `ImageRef`, `Texture`, `FontRef` and
    // `Svg` are user-facing API, and their koffi shapes are registered
    // (see `types::should_emit`). Skipping them here hid ~290 exported
    // functions behind `azul.__ffi.lib`.
    !matches!(
        s.category,
        TypeCategory::Recursive
            // A borrowed slice is `{ptr, len}` over memory the CALLER owns.
            // Its `_delete` is a no-op `drop_in_place` and its `_clone`
            // duplicates the borrow, so a wrapper class - which registers a
            // finalizer - would hand user code a way to free, or to double-
            // free, someone else's buffer. Raw FFI access only.
            | TypeCategory::VecRef
            | TypeCategory::GenericTemplate
            | TypeCategory::DestructorOrClone
            | TypeCategory::CallbackTypedef
    )
}

/// Does this monomorphized generic alias get a wrapper class?
///
/// A monomorphized alias (`StyleBackgroundContentValue =
/// CssPropertyValue<StyleBackgroundContent>`) is a real C type - azul.h
/// emits `union AzStyleBackgroundContentValue` and libazul exports its
/// derives - but it lives in `ir.type_aliases`, so `find_struct` /
/// `find_enum` never see it. Without this the binding emitted the koffi
/// registration and the FFI declarations for 119 such types and then no
/// idiomatic surface at all.
///
/// A `SimpleEnum` monomorphization is an `uint32_t` on the wire, exposed
/// as a frozen `Enums.<name>` table like every other unit enum, so it
/// gets no class. An alias whose name a struct or enum also carries
/// would emit a duplicate `class`, and one with no functions has nothing
/// to put in a class body.
pub fn should_emit_alias(ta: &TypeAliasDef, ir: &CodegenIR) -> bool {
    let Some(mono) = ta.monomorphized_def.as_ref() else {
        return false;
    };
    if matches!(mono.kind, MonomorphizedKind::SimpleEnum { .. }) {
        return false;
    }
    if ir.find_struct(&ta.name).is_some() || ir.find_enum(&ta.name).is_some() {
        return false;
    }
    ir.functions_for_class(&ta.name).next().is_some()
}

pub fn should_emit_enum(e: &EnumDef) -> bool {
    if !e.generic_params.is_empty() {
        return false;
    }
    !matches!(
        e.category,
        TypeCategory::Recursive
            | TypeCategory::VecRef
            | TypeCategory::Boxed
            | TypeCategory::GenericTemplate
            | TypeCategory::DestructorOrClone
            | TypeCategory::CallbackTypedef
    )
}

fn has_delete_for(class: &str, ir: &CodegenIR) -> bool {
    ir.functions_for_class(class)
        .any(|f| f.kind == FunctionKind::Delete)
}

/// Unit-only enums are exposed as frozen constant tables, not classes.
fn is_unit_only_enum(e: &EnumDef) -> bool {
    !e.is_union
        && e.variants
            .iter()
            .all(|v| matches!(v.kind, EnumVariantKind::Unit))
}

/// The JS wrapper class name for an IR type, if this module emits one.
/// Mirrors exactly the conditions under which `emit_struct_wrapper` /
/// `emit_enum_wrapper` produce a `class`: a struct passes
/// [`should_emit_struct`] and has at least one function; a data-bearing
/// enum passes [`should_emit_enum`]. Used to wrap by-value returns.
pub(super) fn node_wrapper_class_for(type_name: &str, ir: &CodegenIR) -> Option<String> {
    let t = type_name.trim();
    if let Some(s) = ir.find_struct(t) {
        if should_emit_struct(s) && ir.functions_for_class(&s.name).next().is_some() {
            return Some(sanitize_export_name(&s.name));
        }
        return None;
    }
    if let Some(e) = ir.find_enum(t) {
        if should_emit_enum(e) && !is_unit_only_enum(e) {
            return Some(sanitize_export_name(&e.name));
        }
        return None;
    }
    // Monomorphized generic alias: `emit_alias_wrapper` produces a class
    // for it under exactly this condition, so a by-value return of one is
    // wrapped like any other owned value.
    if let Some(ta) = ir.find_type_alias(t) {
        if should_emit_alias(ta, ir) {
            return Some(sanitize_export_name(&ta.name));
        }
    }
    None
}

// ============================================================================
// Struct wrapper
// ============================================================================

fn emit_struct_wrapper(b: &mut CodeBuilder, ir: &CodegenIR, s: &StructDef) {
    let class = sanitize_export_name(&s.name);
    let ffi = ffi_type_name(&s.name);
    let funcs: Vec<&FunctionDef> = ir.functions_for_class(&s.name).collect();
    if funcs.is_empty() {
        // Nothing useful to wrap; the FFI type is registered above and
        // power users can reach it via `azul.__ffi`.
        return;
    }
    let has_delete = has_delete_for(&s.name, ir);

    if !s.doc.is_empty() {
        b.line("/**");
        for d in &s.doc {
            b.line(&format!(" * {}", jsdoc_escape(d)));
        }
        b.line(" */");
    }

    b.line(&format!("class {} {{", class));
    b.indent();

    // Private storage. We use the `_ptr` convention rather than `#ptr`
    // because some bundlers / older runtimes still mishandle private
    // class fields. The leading underscore is a soft-private marker.
    b.line("/** @type {*} */");
    b.line("_ptr;");
    b.blank();

    // Per-class FinalizationRegistry. Created once at class-definition
    // time; instances register themselves in their constructor.
    if has_delete {
        b.line(&format!(
            "static _registry = makeRegistry((ptr) => lib.{}_delete(ptr));",
            ffi
        ));
        b.blank();
        emit_clone_raw(b, ir, &ffi);
    }

    // Constructor: takes a raw FFI pointer. Public callers should use
    // the static factories below (`create()`, `createDefault()`, etc.).
    b.line("/**");
    b.line(" * Wrap an existing FFI value (takes ownership for GC purposes).");
    b.line(" * Most callers should use the static factory methods instead.");
    b.line(" * @param {*} ptr koffi struct value / raw FFI pointer of a native value");
    b.line(" */");
    b.line("constructor(ptr) {");
    b.indent();
    b.line("this._ptr = ptr;");
    if has_delete {
        b.line(&format!("{}._registry.register(this, ptr, this);", class));
    }
    b.dedent();
    b.line("}");
    b.blank();

    // Raw accessor.
    b.line("/** Return the underlying FFI value. Use with care. */");
    b.line("get raw() { return this._ptr; }");
    b.blank();

    // Idiomatic console.log output.
    b.line(&format!(
        "[Symbol.for('nodejs.util.inspect.custom')]() {{ return `{} {{ ptr: ${{this._ptr}} }}`; }}",
        class
    ));
    b.blank();

    // Fluent `.with(opts)` builder. Recursively assigns nested object
    // literals into the underlying koffi struct's fields (keys in C
    // spelling or lowerCamel), auto-converting JS strings to AzString
    // and unwrapping wrapper instances via `_ptr`. Returns `this`.
    // Calling on a wrapper whose `_ptr` is an opaque pointer (not a
    // koffi struct) is a user error and throws.
    b.line("/**");
    b.line(" * Fluent builder: recursively assign `opts` into the wrapper's");
    b.line(" * underlying koffi struct fields. Keys may be spelled as in the C");
    b.line(" * header (`window_state`) or lowerCamel (`windowState`); unknown");
    b.line(" * keys throw. JS strings auto-convert to AzString. Returns this.");
    b.line(" */");
    b.line("with(opts) {");
    b.indent();
    b.line(&format!("_applyOpts(this._ptr, opts, '{}', '{}');", class, ffi));
    b.line("return this;");
    b.dedent();
    b.line("}");
    b.blank();

    // `get`/`set` per public field (`opts.windowState.title = 'x'`).
    emit_field_accessors(b, ir, accessor_fields(s), &class, &funcs);

    // AzString gets a `toString()` override that decodes the wrapped
    // UTF-8 bytes into a JS string (`_ptr` is the koffi-decoded struct
    // value, so the field walk happens in JS; no re-decode).
    if matches!(s.category, TypeCategory::String) {
        b.line("/** Decode the wrapped UTF-8 bytes into a JS string. */");
        b.line("toString() {");
        b.indent();
        b.line("return _azStringDecode(this._ptr);");
        b.dedent();
        b.line("}");
        b.blank();
    }

    // Phase J.1 (Node): shared detector. Emit `<smart>(data, fn)` for
    // every method matching with_on_*(self, RefAny, <CallbackWrapper>).
    // `withOnClick(data, fn)` itself already accepts a plain function
    // (see `emit_callback_register_lines`); the smart sibling is the
    // shorter spelling every binding offers.
    for func in ir.functions_for_class(&s.name) {
        let Some((smart_snake, wrapper_kind)) = smart_callback_setter_info(func) else {
            continue;
        };
        let smart = js_method_name(&smart_snake);
        let target = js_method_name(&func.method_name);
        b.line("/**");
        b.line(&format!(
            " * Smart builder for {}: JS value + handler fn. Host-invoker",
            target
        ));
        b.line(" * registration is hidden.");
        b.line(" */");
        b.line(&format!("{}(data, fn) {{", smart));
        b.indent();
        b.line(&format!(
            "return this.{}(data, registerCallback('{}', fn));",
            target, wrapper_kind
        ));
        b.dedent();
        b.line("}");
        b.blank();
    }

    // Layout-callback factory pattern (shared detector): the class has a
    // `_default` factory and a 1-arg constructor taking a host-invoker
    // callback *typedef* (raw fn pointer, no ctx slot at the C ABI).
    // `emit_static_factory` emits that constructor under its api.json
    // name with a body that registers the JS function through the
    // host-invoker table and splices the `{cb, ctx}` struct into the
    // default value's nested field. Everything (class, default factory,
    // wrapper kind, field path) is IR-derived.
    let factory_info = layout_callback_factory_info(s, ir);

    // api.json declares the OpenGL enum values on their owning class.
    // They are plain compile-time numbers, so they belong on the class as
    // a frozen static table rather than behind an FFI call.
    emit_constants_static(b, ir, &s.name);

    // Methods: Method, MethodMut, DeepCopy, plus static factories
    // (Constructor, StaticMethod, Default). `DebugToString` is handled
    // by `emit_debug_to_string` below (it decodes the returned AzString
    // instead of yielding the raw koffi struct), and the ordering /
    // hashing / equality derives by `emit_value_semantics`; emitting
    // either here as well would define the same member twice, and in JS
    // the LATER definition silently wins.
    for f in &funcs {
        match f.kind {
            FunctionKind::Method | FunctionKind::MethodMut => {
                emit_instance_method(b, f, &class, has_delete, ir);
            }
            FunctionKind::DeepCopy => {
                emit_instance_alias(b, f, "clone", &class);
            }
            FunctionKind::Constructor | FunctionKind::StaticMethod | FunctionKind::Default => {
                emit_static_factory(b, f, &class, ir, factory_info.as_ref());
            }
            // Delete is wired through the FinalizationRegistry plus the
            // explicit `delete()` at the end of the class body; the
            // remaining kinds are emitted by the helpers named above, and
            // EnumVariantConstructor does not occur on a struct.
            _ => {}
        }
    }

    emit_node_memberwise(b, s, &class, ir);

    // equals / hash / compare / partialCompare, each routed through its C
    // export.
    emit_value_semantics(b, ir, &s.name, &class);

    // toString() routed through `Az<X>_toDbgString`, decoding the returned
    // AzString. The string type already has a `toString()` that decodes
    // its own bytes, and a class with its own `to_string` method has one
    // too, so in both cases the debug form takes the secondary name.
    emit_debug_to_string(
        b,
        ir,
        &s.name,
        !matches!(s.category, TypeCategory::String) && !emits_own_to_string(&funcs),
    );

    // Phase I.1.7 (Node): if this wrapper is a Vec (ptr/len/cap/destructor
    // shape), expose Symbol.iterator so `for (const x of vec)` works.
    emit_node_iterator_if_vec(b, s, ir);
    emit_node_from_list(b, s, &class, ir);

    // Explicit `delete()` for callers who need deterministic disposal.
    if has_delete {
        b.line("/**");
        b.line(" * Explicitly free the underlying native resources. After calling");
        b.line(" * delete(), the wrapper must not be used. Calling delete() twice is");
        b.line(" * a no-op.");
        b.line(" */");
        b.line("delete() {");
        b.indent();
        b.line("if (this._ptr === null || this._view === true) return;");
        b.line(&format!("{}._registry.unregister(this);", class));
        b.line(&format!("lib.{}_delete(this._ptr);", ffi));
        b.line("this._ptr = null;");
        b.dedent();
        b.line("}");
        b.blank();
    }

    b.dedent();
    b.line("}");
    b.blank();
}

// ============================================================================
// Field access
// ============================================================================

/// How JS reaches one struct field.
enum NodeField {
    /// A number, bool or unit-enum constant: read and written as it stands.
    Scalar,
    /// The string type: decoded on read, a fresh AzString on write.
    Str,
    /// A koffi-registered struct / tagged union / monomorphized alias, by its
    /// C name; `class` is its wrapper class, if this module emits one.
    Aggregate { ffi: String, class: Option<String> },
}

/// The [`NodeField`] shape of a field, or `None` for a field JS must not
/// touch: a pointer / reference, a callback (typedef or wrapper), a `RefAny`,
/// a generic or anything koffi does not register by value.
fn node_field(field: &FieldDef, ir: &CodegenIR) -> Option<NodeField> {
    if !field.is_public || field.ref_kind != FieldRefKind::Owned {
        return None;
    }
    let t = field.type_name.trim();
    if t.contains(['<', '[', '*', '&']) {
        return None;
    }
    if let Some(s) = ir.find_struct(t) {
        return match s.category {
            TypeCategory::String => Some(NodeField::Str),
            TypeCategory::RefAny
            | TypeCategory::Recursive
            | TypeCategory::VecRef
            | TypeCategory::GenericTemplate
            | TypeCategory::DestructorOrClone
            | TypeCategory::CallbackTypedef => None,
            _ if is_callback_wrapper(ir, t) || !should_emit_struct(s) => None,
            _ => Some(NodeField::Aggregate {
                ffi: ffi_type_name(t),
                class: node_wrapper_class_for(t, ir),
            }),
        };
    }
    if let Some(e) = ir.find_enum(t) {
        if !should_emit_enum(e) {
            return None;
        }
        if is_unit_only_enum(e) {
            return Some(NodeField::Scalar);
        }
        return Some(NodeField::Aggregate {
            ffi: ffi_type_name(t),
            class: node_wrapper_class_for(t, ir),
        });
    }
    if let Some(ta) = ir.find_type_alias(t) {
        return match ta.monomorphized_def.as_ref().map(|m| &m.kind) {
            Some(MonomorphizedKind::SimpleEnum { .. }) => Some(NodeField::Scalar),
            Some(_) => Some(NodeField::Aggregate {
                ffi: ffi_type_name(t),
                class: node_wrapper_class_for(t, ir),
            }),
            // A plain alias (`GLuint = u32`) is its target on the wire.
            None => match map_type_to_koffi(t, ir).as_str() {
                "void *" | "void" => None,
                k if k.starts_with("Az") => None,
                _ => Some(NodeField::Scalar),
            },
        };
    }
    match map_type_to_koffi(t, ir).as_str() {
        "bool" | "uint8_t" | "int8_t" | "uint16_t" | "int16_t" | "uint32_t" | "int32_t"
        | "uint64_t" | "int64_t" | "float" | "double" | "size_t" | "intptr_t" => {
            Some(NodeField::Scalar)
        }
        // Callback typedefs (registered fn pointers), opaque pointers.
        _ => None,
    }
}

/// The fields of a struct that `_FIELDS` and the accessors describe: only the
/// user-facing struct categories. A Vec / String / boxed handle's fields are
/// its internals (`ptr`, `len`, `run_destructor`): writing one would corrupt it.
fn accessor_fields<'a>(s: &'a StructDef) -> &'a [FieldDef] {
    if matches!(s.category, TypeCategory::Regular | TypeCategory::CallbackDataPair)
        && should_emit_struct(s)
    {
        &s.fields
    } else {
        &[]
    }
}

/// `const _FIELDS = { AzFullWindowState: { title: 'AzString', ... }, ... }`:
/// the C type of every non-scalar field, per struct, so `_applyOpts` /
/// `_setField` know which `<T>_delete` releases a field's old value, and the
/// type of a nested struct a plain object literal recurses into.
fn emit_field_type_table(b: &mut CodeBuilder, ir: &CodegenIR) {
    let string_ffi = string_struct(ir).map(|s| ffi_type_name(&s.name));
    let row = |fields: &[FieldDef]| -> Vec<String> {
        fields
            .iter()
            .filter_map(|f| match node_field(f, ir)? {
                NodeField::Scalar => None,
                NodeField::Str => Some(format!("{}: '{}'", f.name, string_ffi.clone()?)),
                NodeField::Aggregate { ffi, .. } => Some(format!("{}: '{}'", f.name, ffi)),
            })
            .collect()
    };
    b.line("// C type of every non-scalar struct field (see `_setField`).");
    b.line("const _FIELDS = {");
    b.indent();
    for s in &ir.structs {
        let entries = row(accessor_fields(s));
        if !entries.is_empty() {
            b.line(&format!("{}: {{ {} }},", ffi_type_name(&s.name), entries.join(", ")));
        }
    }
    for ta in &ir.type_aliases {
        if !should_emit_alias(ta, ir) {
            continue;
        }
        if let Some(MonomorphizedKind::Struct { fields }) =
            ta.monomorphized_def.as_ref().map(|m| &m.kind)
        {
            let entries = row(fields);
            if !entries.is_empty() {
                b.line(&format!("{}: {{ {} }},", ffi_type_name(&ta.name), entries.join(", ")));
            }
        }
    }
    b.dedent();
    b.line("};");
    b.blank();
    emit_option_field_table(b, ir);
}

/// `const _OPTIONS = { AzOptionCallback: [() => OptionCallback, _moveArg], ... }`: for every
/// Option type a field of `_FIELDS` has, the wrapper class (looked up when used, the classes are
/// defined further down) and the function that makes the payload native, so `_setField` can
/// build the Some from a payload.
fn emit_option_field_table(b: &mut CodeBuilder, ir: &CodegenIR) {
    let mut options = std::collections::BTreeMap::new();
    let mut collect = |fields: &[FieldDef]| {
        for f in fields {
            if !matches!(node_field(f, ir), Some(NodeField::Aggregate { .. })) {
                continue;
            }
            if let Some(o) = node_option_any(&f.type_name, ir) {
                let class = match &o.class {
                    Some(c) => format!("() => {}", c),
                    None => "null".to_string(),
                };
                options.insert(o.ffi.clone(), format!("[{}, {}]", class, o.map_in));
            }
        }
    };
    for s in &ir.structs {
        collect(accessor_fields(s));
    }
    for ta in &ir.type_aliases {
        if !should_emit_alias(ta, ir) {
            continue;
        }
        if let Some(MonomorphizedKind::Struct { fields }) =
            ta.monomorphized_def.as_ref().map(|m| &m.kind)
        {
            collect(fields);
        }
    }
    b.line("// Option types of the fields above: [wrapper class, payload mapper] (see `_setField`).");
    b.line("const _OPTIONS = {");
    b.indent();
    for (ffi, entry) in &options {
        b.line(&format!("{}: {},", ffi, entry));
    }
    b.dedent();
    b.line("};");
    b.blank();
}

/// `static _cloneRaw(p)`: deep-copy a raw value of this type through its
/// `_clone` export. `_moveArg` uses it to move a field VIEW into a call
/// without taking the parent's bytes. No `_clone`, no member (`_moveArg`
/// then refuses rather than shallow-copying).
fn emit_clone_raw(b: &mut CodeBuilder, ir: &CodegenIR, ffi: &str) {
    let type_name = ffi.strip_prefix("Az").unwrap_or(ffi);
    if let Some(clone) = node_clone_fn(type_name, ir) {
        b.line(&format!(
            "static _cloneRaw(p) {{ return lib.{}(p); }}",
            sanitize_js_identifier(clone)
        ));
        b.blank();
    }
}

/// `get name()` / `set name(v)` for every field JS may touch, named in
/// lowerCamel (`window_state` -> `windowState`).
///
/// - a scalar reads and writes the koffi field as it stands;
/// - a string decodes on read (the field keeps its bytes) and is set
///   through `_setField` (old AzString released, fresh one moved in);
/// - a struct / union is a VIEW on read (`_fieldView`: writes through it
///   change this object, so nested writes work) and is set through
///   `_setField` (old value released with its `_delete`, a wrapper
///   argument consumed, a view argument deep-copied).
///
/// A member of the class already owns a name (an api.json method wins);
/// that field stays writable through `with({ field: v })`.
fn emit_field_accessors(
    b: &mut CodeBuilder,
    ir: &CodegenIR,
    fields: &[FieldDef],
    class: &str,
    funcs: &[&FunctionDef],
) {
    // allow-api-name: the members this module emits on every wrapper class.
    const FIXED: &[&str] = &[
        "constructor", "raw", "with", "delete", "clone", "toString", "toDebugString",
        "equals", "hash", "compare", "partialCompare",
    ];
    let mut taken: std::collections::BTreeSet<String> =
        FIXED.iter().map(|s| s.to_string()).collect();
    for f in funcs {
        taken.insert(js_method_name(&f.method_name));
        if let Some((smart, _)) = smart_callback_setter_info(f) {
            taken.insert(js_method_name(&smart));
        }
    }
    let string_ffi = string_struct(ir)
        .map(|st| ffi_type_name(&st.name))
        .unwrap_or_else(|| "AzString".to_string());
    for field in fields {
        let Some(kind) = node_field(field, ir) else {
            continue;
        };
        let js = sanitize_js_identifier(&crate::utils::string::snake_case_to_lower_camel(
            &field.name,
        ));
        if js.starts_with('_') || !taken.insert(js.clone()) {
            continue;
        }
        let f = &field.name;
        let path = format!("{}.{}", class, js);
        // An Option field reads as `null` / the value (a copy) and is written
        // from `null` / the value.
        if let Some(o) = node_option(&field.type_name, ir) {
            let has = |suffix: &str| {
                ir.functions_for_class(field.type_name.trim())
                    .any(|g| g.c_name == format!("{}_{}", o.ffi, suffix))
            };
            let del = if has("delete") {
                format!("lib.{}_delete", o.ffi)
            } else {
                "null".to_string()
            };
            let copy = if has("clone") {
                format!("lib.{}_clone(this._ptr.{})", o.ffi, f)
            } else {
                format!("this._ptr.{}", f)
            };
            b.line(&format!(
                "get {}() {{ return _optTake({}, {}, {}); }}",
                js, copy, if has("clone") { del.as_str() } else { "null" }, o.wrap_out
            ));
            let release = if has("delete") {
                format!("lib.{}_delete(this._ptr.{}); ", o.ffi, f)
            } else {
                String::new()
            };
            b.line(&format!(
                "set {}(v) {{ const nv = {}; {}this._ptr.{} = nv; _consume(v); }}",
                js,
                o.into_raw("v"),
                release,
                f
            ));
            b.blank();
            continue;
        }
        match kind {
            NodeField::Scalar => {
                b.line(&format!("get {}() {{ return this._ptr.{}; }}", js, f));
                b.line(&format!("set {}(v) {{ this._ptr.{} = v; }}", js, f));
            }
            NodeField::Str => {
                b.line(&format!(
                    "get {}() {{ return _azStringDecode(this._ptr.{}); }}",
                    js, f
                ));
                b.line(&format!(
                    "set {}(v) {{ _setField(this._ptr, '{}', '{}', v, '{}'); }}",
                    js, f, string_ffi, path
                ));
            }
            NodeField::Aggregate { ffi, class: field_class } => {
                match field_class {
                    Some(c) => b.line(&format!(
                        "get {}() {{ return _fieldView({}, this, '{}'); }}",
                        js, c, f
                    )),
                    // No wrapper class: the koffi value itself, which is
                    // this struct's own nested object (writes go through).
                    None => b.line(&format!("get {}() {{ return this._ptr.{}; }}", js, f)),
                }
                b.line(&format!(
                    "set {}(v) {{ _setField(this._ptr, '{}', '{}', v, '{}'); }}",
                    js, f, ffi, path
                ));
            }
        }
        b.blank();
    }
}

// ============================================================================
// Tagged-union enum wrapper
// ============================================================================

fn emit_enum_wrapper(b: &mut CodeBuilder, ir: &CodegenIR, e: &EnumDef) {
    let class = sanitize_export_name(&e.name);
    let ffi = ffi_type_name(&e.name);
    let funcs: Vec<&FunctionDef> = ir.functions_for_class(&e.name).collect();
    let has_delete = has_delete_for(&e.name, ir);

    // Unit-only enums are exposed as frozen objects, not as classes.
    // Only data-bearing enums get a class wrapper.
    if is_unit_only_enum(e) {
        b.line(&format!(
            "// {0} is a unit-only enum; numeric constants live on Enums.{0}.",
            e.name
        ));
        b.line(&format!("const {0} = Enums.{0};", class));
        b.blank();
        return;
    }

    if !e.doc.is_empty() {
        b.line("/**");
        for d in &e.doc {
            b.line(&format!(" * {}", jsdoc_escape(d)));
        }
        b.line(" */");
    }

    b.line(&format!("class {} {{", class));
    b.indent();

    b.line("/** @type {*} */");
    b.line("_ptr;");
    b.blank();

    if has_delete {
        b.line(&format!(
            "static _registry = makeRegistry((ptr) => lib.{}_delete(ptr));",
            ffi
        ));
        b.blank();
        emit_clone_raw(b, ir, &ffi);
    }

    // Tag constants accessible as static members for caller-side checks.
    b.line("/** Discriminator-tag values (one per variant). */");
    b.line(&format!("static Tag = Enums.{}_Tag;", e.name));
    b.blank();

    b.line("constructor(ptr) {");
    b.indent();
    b.line("this._ptr = ptr;");
    if has_delete {
        b.line(&format!("{}._registry.register(this, ptr, this);", class));
    }
    b.dedent();
    b.line("}");
    b.blank();

    b.line("get raw() { return this._ptr; }");
    b.blank();

    b.line(&format!(
        "[Symbol.for('nodejs.util.inspect.custom')]() {{ return `{} {{ ptr: ${{this._ptr}} }}`; }}",
        class
    ));
    b.blank();

    // Per-variant predicates. Each variant's payload struct begins
    // with a `tag` field at offset 0; reading through any one of them
    // yields the same value because of the union layout.
    if e.is_union {
        if let Some(first) = e.variants.first() {
            let first_field = sanitize_js_identifier(&first.name);
            b.line("/** Return the variant discriminator tag value (an int). */");
            b.line("tag() {");
            b.indent();
            b.line("// Read through the first variant's `tag` field; every variant");
            b.line("// payload struct begins with the same tag, so this is layout-safe.");
            b.line(&format!(
                "return this._ptr ? this._ptr.{}.tag : -1;",
                first_field
            ));
            b.dedent();
            b.line("}");
            b.blank();
        }
        for v in &e.variants {
            let pred = format!("is{}", v.name);
            b.line(&format!(
                "/** True if this {} value carries the {} variant. */",
                e.name, v.name
            ));
            b.line(&format!("{}() {{", pred));
            b.indent();
            b.line(&format!(
                "return this.tag() === {}.Tag.{};",
                class,
                sanitize_js_identifier(&v.name)
            ));
            b.dedent();
            b.line("}");
            b.blank();
            // A per-variant payload extractor would have to name a shape
            // that differs for every variant; `this.raw.<variantField>` is
            // the escape hatch for callers that need the payload directly.
        }
    }

    emit_constants_static(b, ir, &e.name);

    for f in &funcs {
        match f.kind {
            FunctionKind::Method | FunctionKind::MethodMut => {
                emit_instance_method(b, f, &class, has_delete, ir);
            }
            FunctionKind::DeepCopy => {
                emit_instance_alias(b, f, "clone", &class);
            }
            FunctionKind::Constructor
            | FunctionKind::StaticMethod
            | FunctionKind::Default
            | FunctionKind::EnumVariantConstructor => {
                emit_static_factory(b, f, &class, ir, None);
            }
            // Delete is the FinalizationRegistry plus the explicit
            // `delete()` below; the derives are emitted by the two helpers
            // that follow, so that each of them is defined exactly once.
            _ => {}
        }
    }

    // The same value-semantics surface the struct wrapper gets: a tagged
    // union derives Eq/Ord/Hash/Debug as readily as a struct does, and
    // leaving them off made `_partialEq` / `_cmp` / `_hash` unreachable
    // for every Option, Result and data-bearing enum in the API.
    emit_value_semantics(b, ir, &e.name, &class);
    emit_debug_to_string(b, ir, &e.name, !emits_own_to_string(&funcs));

    if has_delete {
        b.line("delete() {");
        b.indent();
        b.line("if (this._ptr === null || this._view === true) return;");
        b.line(&format!("{}._registry.unregister(this);", class));
        b.line(&format!("lib.{}_delete(this._ptr);", ffi));
        b.line("this._ptr = null;");
        b.dedent();
        b.line("}");
        b.blank();
    }

    b.dedent();
    b.line("}");
    b.blank();
}

// ============================================================================
// Method emission helpers
// ============================================================================

/// `Vec.fromList(items)`: a Vec built from a JS array. `copyFromPtr` clones the items, so the
/// caller keeps its own.
///
/// The items are JS strings, JS numbers or wrappers of a class. A Vec of anything else has no
/// list constructor.
fn emit_node_from_list(b: &mut CodeBuilder, s: &StructDef, class: &str, ir: &CodegenIR) {
    use super::super::managed_lang_helpers::{vec_list_or_union, VecItems};
    let Some(list) = vec_list_or_union(s, ir) else {
        return;
    };
    let copy = &list.copy.c_name;
    let (doc, prep, cleanup) = match &list.items {
        VecItems::Prim(_) => (
            "A Vec of the numbers (copied into native memory by `copyFromPtr`).",
            "const _raw = Array.from(items);",
            "",
        ),
        VecItems::Str => (
            "A Vec of the strings (`copyFromPtr` clones them).",
            "const _raw = Array.from(items, (x) => _azString(x));",
            "for (const x of _raw) lib.AzString_delete(x);",
        ),
        VecItems::Wrapper(_) | VecItems::Raw(_) => (
            "A Vec of clones of the items (the caller keeps its own).",
            "const _raw = Array.from(items, (x) => {\n            if (x._ptr == null) throw new TypeError('azul: an item of the list is closed or moved');\n            return x._ptr;\n        });",
            "",
        ),
    };
    b.line("/**");
    b.line(&format!(" * {doc}"));
    b.line(" * @param {Iterable} items");
    b.line(" */");
    b.line("static fromList(items) {");
    b.indent();
    b.line(prep);
    b.line(&format!("const _ret = lib.{copy}(_raw, _raw.length);"));
    if !cleanup.is_empty() {
        b.line(cleanup);
    }
    b.line(&format!("return new {class}(_ret);"));
    b.dedent();
    b.line("}");
    b.blank();
}

/// `static create(x, y)` for a struct that has no `create` of its own: the value is its fields,
/// given in declaration order. A plain-data struct (`SvgPoint`, `SvgLine`,
/// `StyleTransformTranslate2D`) takes a wrapper or a koffi struct value for a struct field and
/// `null` or the value for an Option field. A struct that owns heap memory (`ListViewRow`) also
/// takes a JS string for a String field, and takes over the wrappers it is given: they are
/// consumed, so that their finalizers never free what the new value now owns.
fn emit_node_memberwise(b: &mut CodeBuilder, s: &StructDef, class: &str, ir: &CodegenIR) {
    use super::super::{
        config::CodegenConfig,
        field_access::{memberwise_fields, owning_record_fields, FieldShape},
    };
    if accessor_fields(s).is_empty() {
        return;
    }
    let config = CodegenConfig::c_header();
    let Some(fields) =
        memberwise_fields(s, ir, &config).or_else(|| owning_record_fields(s, ir, &config))
    else {
        return;
    };
    let mut params = Vec::new();
    let mut entries = Vec::new();
    let mut taken = Vec::new();
    for (field, shape) in &fields {
        let param = sanitize_js_identifier(&crate::utils::string::snake_case_to_lower_camel(
            &field.name,
        ));
        let param = if param.starts_with(|c: char| c.is_ascii_digit()) {
            format!("_{}", param)
        } else {
            param
        };
        let value = match (node_option(&field.type_name, ir), shape) {
            (Some(o), _) => o.into_raw(&param),
            (None, FieldShape::Str { .. }) => format!("_azString({})", param),
            (None, _) => format!("_moveArg({})", param),
        };
        entries.push(format!("{}: {}", sanitize_js_identifier(&field.name), value));
        if shape.delete().is_some() {
            taken.push(param.clone());
        }
        params.push(param);
    }
    b.line("/**");
    b.line(" * Builds the value from its field values, in declaration order.");
    b.line(" */");
    b.line(&format!("static create({}) {{", params.join(", ")));
    b.indent();
    let built = format!("new {}({{ {} }})", class, entries.join(", "));
    if taken.is_empty() {
        b.line(&format!("return {};", built));
    } else {
        b.line(&format!("const _ret = {};", built));
        for param in &taken {
            b.line(&format!("_consume({});", param));
        }
        b.line("return _ret;");
    }
    b.dedent();
    b.line("}");
    b.blank();
}

/// Vec → host-iterable. Three element shapes (mirrors the
/// Java/Kotlin/C#/Ruby/Lua Vec-iterator clone-via-_clone fix):
///
///   - Primitive element (`u8`/`i32`/`f64`/...): `buf[i]` is a JS Number — value-decoded by koffi,
///     fully independent. `buf` is the array `azulFFI.readArray(ptr, <type>, len)` reads out of the Vec's
///     `void *` buffer.
///   - Wrapper-class element with `_deepCopy`: clone each element via
///     `lib.Az<Elem>_deepCopy(buf[i])`, wrap in `new <Elem>(__cloned)`. Safe past the Vec being
///     closed.
///   - Fallback (no clone): yield `buf[i]` with a doc comment warning the user not to retain past
///     Vec lifetime.
fn emit_node_iterator_if_vec(b: &mut CodeBuilder, s: &StructDef, ir: &CodegenIR) {
    if !crate::codegen::v2::ir::is_vec_field_count(s.fields.iter().map(|f| f.name.as_str())) {
        return;
    }
    if s.fields[0].name != "ptr" || s.fields[1].name != "len" || s.fields[2].name != "cap" {
        return;
    }
    if s.fields[1].type_name.trim() != "usize" {
        return;
    }

    // Strip `*const T` / `*mut T` to recover element T (mirrors
    // Java's detect_vec_elem_type_jvm).
    let elem_raw = s.fields[0].type_name.trim();
    let elem_ty = elem_raw
        .strip_prefix("*const ")
        .or_else(|| elem_raw.strip_prefix("*mut "))
        .map(str::trim)
        .unwrap_or(elem_raw)
        .to_string();
    let is_primitive = matches!(
        elem_ty.as_str(),
        "u8" | "i8"
            | "u16"
            | "i16"
            | "u32"
            | "i32"
            | "u64"
            | "i64"
            | "f32"
            | "f64"
            | "bool"
            | "usize"
            | "isize"
    );
    let has_clone = node_has_clone(&elem_ty, ir);
    let wrapper_class = node_wrapper_class_for(&elem_ty, ir)
        .filter(|_| node_has_delete(&elem_ty, ir));

    b.line("/**");
    if is_primitive {
        b.line(" * Iterate the underlying Vec — yields Number-typed");
        b.line(" * primitive elements decoded by-value (safe past close).");
    } else if has_clone && wrapper_class.is_some() {
        b.line(" * Iterate the underlying Vec — each yielded element is");
        b.line(" * deep-cloned via the type's clone export so the");
        b.line(" * returned wrapper owns its own heap allocations and");
        b.line(" * survives the Vec being closed.");
    } else {
        b.line(" * Iterate the underlying Vec — yielded elements borrow");
        b.line(" * from the Vec's buffer; don't keep them past the Vec's");
        b.line(" * lifetime. No clone export available for the element");
        b.line(" * type.");
    }
    b.line(" */");
    b.line("*[Symbol.iterator]() {");
    b.indent();
    b.line("if (this._ptr == null) return;");
    b.line("const n = Number(this._ptr.len);");
    b.line("if (n === 0) return;");
    // The `ptr` field is an opaque `void *`: the elements are read out of native memory by type.
    b.line(&format!(
        "const buf = azulFFI.readArray(this._ptr.ptr, '{}', n);",
        map_type_to_koffi(&elem_ty, ir)
    ));
    b.line("for (let i = 0; i < n; i++) {");
    b.indent();
    match (is_primitive, has_clone, wrapper_class) {
        (true, _, _) => b.line("yield buf[i];"),
        (false, true, Some(class)) => {
            b.line(&format!(
                "const __cloned = lib.{}(buf[i]);",
                node_clone_fn(&elem_ty, ir).unwrap_or_default()
            ));
            b.line(&format!("yield new {}(__cloned);", class));
        }
        _ => b.line("yield buf[i];"),
    }
    b.dedent();
    b.line("}");
    b.dedent();
    b.line("}");
    b.blank();
}

/// The `Az<Type>_<kind>` function the IR declares for `type_name`, if
/// there is one. Every derive-backed member below is gated on the export
/// existing — never on a list of type names — so a type that derives
/// nothing simply gets no member, and a type api.json grows a derive for
/// gets one without touching this file.
fn trait_fn<'a>(ir: &'a CodegenIR, type_name: &str, kind: FunctionKind) -> Option<&'a FunctionDef> {
    ir.functions_for_class(type_name)
        .find(|f| f.kind == kind)
}

/// Does one of this class's api.json methods already land on the JS
/// member `toString`? (`Json::to_string` and `Url::to_string` are the
/// `Display` impls.) The debug formatter must then take the secondary
/// name: defining a member twice is legal JS and the later definition
/// silently wins, which would replace the type's own rendering with its
/// `{:?}` form.
fn emits_own_to_string(funcs: &[&FunctionDef]) -> bool {
    funcs.iter().any(|f| {
        matches!(
            f.kind,
            FunctionKind::Method
                | FunctionKind::MethodMut
                | FunctionKind::Constructor
                | FunctionKind::StaticMethod
                | FunctionKind::Default
                | FunctionKind::EnumVariantConstructor
        ) && js_method_name(&f.method_name) == "toString"
    })
}

/// The value-semantics surface every wrapped type shares: `equals`,
/// `hash`, `compare` and `partialCompare`. Each one dispatches to the C
/// export, because the answer has to be the one Rust gives: a JS-side
/// field walk over a koffi struct would compare padding, miss the
/// contents behind a `Vec`'s `ptr`, and disagree with the hash the
/// engine itself uses as a cache key.
///
/// `equals` and `hash` are emitted together, in that order, whenever
/// both exports exist: two values that compare equal must hash equal,
/// and a wrapper with `equals()` and no `hash()` is a value a `Map` can
/// only key by identity.
///
/// The C ordering encoding is `0 = Less`, `1 = Equal`, `2 = Greater`
/// (see the `Ord` shim in `lang_rust`), with `255` reserved by
/// `PartialOrd` for "these two do not compare". `compare` translates
/// that to the `Array.prototype.sort` shape (`-1 / 0 / 1`) so a wrapper
/// array sorts with `arr.sort((a, b) => a.compare(b))`; `partialCompare`
/// adds `null` for the 255 case.
fn emit_value_semantics(b: &mut CodeBuilder, ir: &CodegenIR, type_name: &str, class: &str) {
    if let Some(f) = trait_fn(ir, type_name, FunctionKind::PartialEq) {
        b.line("/**");
        b.line(&format!(
            " * Value equality routed through `lib.{}`. JS has no `==`",
            f.c_name
        ));
        b.line(" * overload, so this is exposed as an explicit method.");
        b.line(" */");
        b.line("equals(other) {");
        b.indent();
        b.line(&format!("if (!(other instanceof {})) return false;", class));
        b.line("if (this._ptr == null || other._ptr == null) return this._ptr === other._ptr;");
        b.line(&format!("return lib.{}(this._ptr, other._ptr);", f.c_name));
        b.dedent();
        b.line("}");
        b.blank();
    }

    if let Some(f) = trait_fn(ir, type_name, FunctionKind::Hash) {
        b.line("/**");
        b.line(&format!(
            " * Value hash routed through `lib.{}`: the hash Rust computes,",
            f.c_name
        ));
        b.line(" * so two values `equals()` accepts always hash alike. Returns the");
        b.line(" * 64-bit integer the C side produced; a disposed wrapper hashes 0.");
        b.line(" */");
        b.line("hash() {");
        b.indent();
        b.line("if (this._ptr == null) return 0;");
        b.line(&format!("return lib.{}(this._ptr);", f.c_name));
        b.dedent();
        b.line("}");
        b.blank();
    }

    // (kind, JS member, does the C side have an "incomparable" answer)
    for (kind, member, partial) in [
        (FunctionKind::Cmp, "compare", false),
        (FunctionKind::PartialCmp, "partialCompare", true),
    ] {
        let Some(f) = trait_fn(ir, type_name, kind) else {
            continue;
        };
        b.line("/**");
        b.line(&format!(
            " * Ordering routed through `lib.{}`, in the shape",
            f.c_name
        ));
        b.line(" * `Array.prototype.sort` wants: negative / zero / positive.");
        if partial {
            b.line(" * `null` means the two values have no ordering at all.");
        }
        b.line(" */");
        b.line(&format!("{}(other) {{", member));
        b.indent();
        b.line(&format!("if (!(other instanceof {})) {{", class));
        b.indent();
        b.line(&format!(
            "throw new TypeError('azul: {}.{}() expects another {}');",
            class, member, class
        ));
        b.dedent();
        b.line("}");
        b.line("if (this._ptr == null || other._ptr == null) {");
        b.indent();
        b.line(&format!(
            "throw new TypeError('azul: {}.{}() on a disposed value');",
            class, member
        ));
        b.dedent();
        b.line("}");
        b.line("// 0 = Less, 1 = Equal, 2 = Greater at the C ABI.");
        b.line(&format!(
            "const __ord = lib.{}(this._ptr, other._ptr);",
            f.c_name
        ));
        if partial {
            b.line("// 255: PartialOrd returned None (an incomparable pair).");
            b.line("if (__ord === 255) return null;");
        }
        b.line("return __ord === 0 ? -1 : (__ord === 2 ? 1 : 0);");
        b.dedent();
        b.line("}");
        b.blank();
    }
}

/// `toString()` routed through `Az<X>_toDbgString`: calls the C
/// formatter, decodes the returned AzString into a JS string and frees
/// it. When the type already owns `toString()` — the string type decodes
/// its own bytes there, which is strictly more useful — the debug form
/// takes the secondary name instead of overwriting it (two definitions
/// of one member are legal JS, and the later one silently wins).
fn emit_debug_to_string(b: &mut CodeBuilder, ir: &CodegenIR, type_name: &str, primary: bool) {
    let Some(f) = trait_fn(ir, type_name, FunctionKind::DebugToString) else {
        return;
    };
    let member = if primary { "toString" } else { "toDebugString" };
    let string_delete = string_struct(ir)
        .filter(|st| node_has_delete(&st.name, ir))
        .map(|st| format!("lib.{}_delete(__s);", ffi_type_name(&st.name)));
    b.line(&format!(
        "/** String repr routed through {}. */",
        f.c_name
    ));
    b.line(&format!("{}() {{", member));
    b.indent();
    b.line("if (this._ptr == null) return '<disposed>';");
    b.line(&format!("const __s = lib.{}(this._ptr);", f.c_name));
    b.line("const __out = _azStringDecode(__s);");
    if let Some(del) = string_delete {
        // The returned AzString is owned by us: free its U8Vec buffer.
        // koffi encodes the decoded JS object into a temporary and
        // passes its address, which is all the destructor needs.
        b.line(&del);
    }
    b.line("return __out;");
    b.dedent();
    b.line("}");
    b.blank();
}

/// The class-level constant table, when api.json declares constants on
/// this type. They are compile-time numbers (the OpenGL enum values on
/// `GlContextPtr`), so they live on the class as a frozen static rather
/// than behind an FFI call: `GlContextPtr.Constants.TEXTURE_2D`. The
/// table itself is built once in `types::generate_constants`.
fn emit_constants_static(b: &mut CodeBuilder, ir: &CodegenIR, type_name: &str) {
    if !ir
        .constants
        .iter()
        .any(|c| c.name.split_once('_').is_some_and(|(cls, _)| cls == type_name))
    {
        return;
    }
    b.line("/**");
    b.line(&format!(
        " * The {} constants api.json declares, frozen. Plain numbers (a",
        type_name
    ));
    b.line(" * 64-bit one is a BigInt); no FFI call is involved in reading one.");
    b.line(" */");
    b.line(&format!(
        "static Constants = Constants.{};",
        sanitize_js_identifier(type_name)
    ));
    b.blank();
}

// ============================================================================
// Monomorphized generic alias wrapper
// ============================================================================

/// A wrapper class for a monomorphized generic alias — the 119
/// `CssPropertyValue<T>` instantiations, the `BoxOrStatic<T>`s, and the
/// concrete `PhysicalSize<u32>` / `PhysicalPosition<i32>`.
///
/// These are real C types (azul.h emits `union AzCaretColorValue`) whose
/// derives libazul exports, but they live in `ir.type_aliases`, so
/// `find_struct` / `find_enum` do not see them and the struct/enum loops
/// above never reach them. Everything below mirrors the two loops: the
/// tagged-union form gets the tag table and per-variant predicates the
/// enum wrapper emits, the struct form gets the `with(opts)` builder the
/// struct wrapper emits, and both get the shared value semantics.
fn emit_alias_wrapper(
    b: &mut CodeBuilder,
    ir: &CodegenIR,
    ta: &TypeAliasDef,
    mono: &MonomorphizedTypeDef,
) {
    let class = sanitize_export_name(&ta.name);
    let ffi = ffi_type_name(&ta.name);
    let funcs: Vec<&FunctionDef> = ir.functions_for_class(&ta.name).collect();
    let has_delete = has_delete_for(&ta.name, ir);
    let variants = match &mono.kind {
        MonomorphizedKind::TaggedUnion { variants, .. } => Some(variants),
        // A `SimpleEnum` alias never reaches here (`should_emit_alias`).
        _ => None,
    };

    b.line("/**");
    if ta.doc.is_empty() {
        b.line(&format!(
            " * `{}`: the monomorphized `{}<{}>`.",
            ta.name,
            ta.target,
            ta.generic_args.join(", ")
        ));
    } else {
        for d in &ta.doc {
            b.line(&format!(" * {}", jsdoc_escape(d)));
        }
    }
    b.line(" */");
    b.line(&format!("class {} {{", class));
    b.indent();

    b.line("/** @type {*} */");
    b.line("_ptr;");
    b.blank();

    if has_delete {
        b.line(&format!(
            "static _registry = makeRegistry((ptr) => lib.{}_delete(ptr));",
            ffi
        ));
        b.blank();
        emit_clone_raw(b, ir, &ffi);
    }

    if variants.is_some() {
        b.line("/** Discriminator-tag values (one per variant). */");
        b.line(&format!("static Tag = Enums.{}_Tag;", ta.name));
        b.blank();
    }

    b.line("/**");
    b.line(" * Wrap an existing FFI value (takes ownership for GC purposes).");
    b.line(" * Most callers should use the static factory methods instead.");
    b.line(" * @param {*} ptr koffi struct value / raw FFI pointer of a native value");
    b.line(" */");
    b.line("constructor(ptr) {");
    b.indent();
    b.line("this._ptr = ptr;");
    if has_delete {
        b.line(&format!("{}._registry.register(this, ptr, this);", class));
    }
    b.dedent();
    b.line("}");
    b.blank();

    b.line("/** Return the underlying FFI value. Use with care. */");
    b.line("get raw() { return this._ptr; }");
    b.blank();

    b.line(&format!(
        "[Symbol.for('nodejs.util.inspect.custom')]() {{ return `{} {{ ptr: ${{this._ptr}} }}`; }}",
        class
    ));
    b.blank();

    match variants {
        Some(variants) => {
            if let Some(first) = variants.first() {
                let first_field = sanitize_js_identifier(&first.name);
                b.line("/** Return the variant discriminator tag value (an int). */");
                b.line("tag() {");
                b.indent();
                b.line("// Read through the first variant's `tag` field; every variant");
                b.line("// payload struct begins with the same tag, so this is layout-safe.");
                b.line(&format!(
                    "return this._ptr ? this._ptr.{}.tag : -1;",
                    first_field
                ));
                b.dedent();
                b.line("}");
                b.blank();
            }
            for v in variants {
                b.line(&format!(
                    "/** True if this {} value carries the {} variant. */",
                    ta.name, v.name
                ));
                b.line(&format!("is{}() {{", v.name));
                b.indent();
                b.line(&format!(
                    "return this.tag() === {}.Tag.{};",
                    class,
                    sanitize_js_identifier(&v.name)
                ));
                b.dedent();
                b.line("}");
                b.blank();
            }
        }
        None => {
            // Struct monomorphization: same fluent builder the struct
            // wrapper offers, over the same koffi struct value.
            b.line("/**");
            b.line(" * Fluent builder: recursively assign `opts` into the wrapper's");
            b.line(" * underlying koffi struct fields. Keys may be spelled as in the C");
            b.line(" * header (`window_state`) or lowerCamel (`windowState`); unknown");
            b.line(" * keys throw. JS strings auto-convert to AzString. Returns this.");
            b.line(" */");
            b.line("with(opts) {");
            b.indent();
            b.line(&format!("_applyOpts(this._ptr, opts, '{}', '{}');", class, ffi));
            b.line("return this;");
            b.dedent();
            b.line("}");
            b.blank();
            if let MonomorphizedKind::Struct { fields } = &mono.kind {
                emit_field_accessors(b, ir, fields, &class, &funcs);
            }
        }
    }

    for f in &funcs {
        match f.kind {
            FunctionKind::Method | FunctionKind::MethodMut => {
                emit_instance_method(b, f, &class, has_delete, ir);
            }
            FunctionKind::DeepCopy => {
                emit_instance_alias(b, f, "clone", &class);
            }
            FunctionKind::Constructor
            | FunctionKind::StaticMethod
            | FunctionKind::Default
            | FunctionKind::EnumVariantConstructor => {
                emit_static_factory(b, f, &class, ir, None);
            }
            _ => {}
        }
    }

    emit_value_semantics(b, ir, &ta.name, &class);
    emit_debug_to_string(b, ir, &ta.name, !emits_own_to_string(&funcs));

    if has_delete {
        b.line("/**");
        b.line(" * Explicitly free the underlying native resources. After calling");
        b.line(" * delete(), the wrapper must not be used. Calling delete() twice is");
        b.line(" * a no-op.");
        b.line(" */");
        b.line("delete() {");
        b.indent();
        b.line("if (this._ptr === null || this._view === true) return;");
        b.line(&format!("{}._registry.unregister(this);", class));
        b.line(&format!("lib.{}_delete(this._ptr);", ffi));
        b.line("this._ptr = null;");
        b.dedent();
        b.line("}");
        b.blank();
    }

    b.dedent();
    b.line("}");
    b.blank();
}

/// Information needed by [`emit_node_option_result_body`] to inline
/// the extraction logic for an Az<Option> / Az<Result> return.
struct NodeOptResultInfo {
    /// "Option" or "Result" — drives the `.Some.tag` vs `.Ok.tag`
    /// path and the empty-return value (null for Option, throw for
    /// Result-Err).
    kind: &'static str,
    /// IR name of the outer enum (e.g. `OptionDom`, `ResultIcuError`)
    /// — looked up to find `Az<X>_delete`.
    outer_name: String,
    /// IR name of the Some/Ok payload type (e.g. `Dom`, `String`).
    payload_ty: String,
}

/// Classify the function's return type into an Option/Result shape +
/// payload type. Returns None for plain returns. Mirrors the JVM
/// `classify_return` predicate.
fn classify_option_result_node(f: &FunctionDef, ir: &CodegenIR) -> Option<NodeOptResultInfo> {
    let rt = f.return_type.as_deref()?.trim();
    // Monomorphized type alias path (most common).
    if let Some(ta) = ir.find_type_alias(rt) {
        if let Some(ref mono) = ta.monomorphized_def {
            if let MonomorphizedKind::TaggedUnion { ref variants, .. } = mono.kind {
                if variants.len() == 2 {
                    let some = variants.iter().find(|v| v.name == "Some");
                    let none = variants.iter().find(|v| v.name == "None");
                    if let (Some(_), Some(sv)) = (none, some) {
                        if let Some(ref pt) = sv.payload_type {
                            return Some(NodeOptResultInfo {
                                kind: "Option",
                                outer_name: rt.to_string(),
                                payload_ty: pt.clone(),
                            });
                        }
                    }
                    let ok = variants.iter().find(|v| v.name == "Ok");
                    let err = variants.iter().find(|v| v.name == "Err");
                    if let (Some(ov), Some(_)) = (ok, err) {
                        if let Some(ref pt) = ov.payload_type {
                            return Some(NodeOptResultInfo {
                                kind: "Result",
                                outer_name: rt.to_string(),
                                payload_ty: pt.clone(),
                            });
                        }
                    }
                }
            }
        }
    }
    // Direct-enum path.
    if let Some(e) = ir.find_enum(rt) {
        if e.variants.len() == 2 {
            let some = e.variants.iter().find(|v| v.name == "Some");
            let none = e.variants.iter().find(|v| v.name == "None");
            if let (Some(_), Some(sv)) = (none, some) {
                if let EnumVariantKind::Tuple(types) = &sv.kind {
                    if types.len() == 1 {
                        return Some(NodeOptResultInfo {
                            kind: "Option",
                            outer_name: rt.to_string(),
                            payload_ty: types[0].0.clone(),
                        });
                    }
                }
            }
            let ok = e.variants.iter().find(|v| v.name == "Ok");
            let err = e.variants.iter().find(|v| v.name == "Err");
            if let (Some(ov), Some(_)) = (ok, err) {
                if let EnumVariantKind::Tuple(types) = &ov.kind {
                    if types.len() == 1 {
                        return Some(NodeOptResultInfo {
                            kind: "Result",
                            outer_name: rt.to_string(),
                            payload_ty: types[0].0.clone(),
                        });
                    }
                }
            }
        }
    }
    None
}

/// True iff `Az<type_name>_delete` is exported by the IR.
fn node_has_delete(type_name: &str, ir: &CodegenIR) -> bool {
    ir.functions_for_class(type_name)
        .any(|f| matches!(f.kind, FunctionKind::Delete))
}

/// True iff `Az<type_name>_deepCopy` (DeepCopy kind) is exported.
fn node_has_clone(type_name: &str, ir: &CodegenIR) -> bool {
    node_clone_fn(type_name, ir).is_some()
}

/// The C name of a type's deep-copy trait function (`AzU8Vec_clone`), if it
/// has one - never a suffix spelled here (`_deepCopy` named 222 functions
/// libazul does not export).
fn node_clone_fn<'a>(type_name: &str, ir: &'a CodegenIR) -> Option<&'a str> {
    ir.functions_for_class(type_name)
        .find(|f| matches!(f.kind, FunctionKind::DeepCopy))
        .map(|f| f.c_name.as_str())
}

/// True iff the IR's struct for `payload_ty` is categorised as a
/// `TypeCategory::String`.
fn node_payload_is_string(payload_ty: &str, ir: &CodegenIR) -> bool {
    ir.find_struct(payload_ty)
        .map(|s| matches!(s.category, TypeCategory::String))
        .unwrap_or(false)
}

/// Emit the body of an Option/Result return inline. `_ret` is the
/// koffi-decoded outer struct already declared.
///
/// Three payload shapes (mirrors JVM 75a1fbcd2):
///   - AzString → decode `payload.vec.{ptr,len}` bytes into a JS string via `_azStringDecode`,
///     then call `Az<Outer>_delete(_ret)` to free the embedded buffer.
///   - Wrapper-class → call `Az<Payload>_deepCopy(payload)` for an independent allocation, wrap
///     in the JS wrapper class, then `Az<Outer>_delete(_ret)` drops the original.
///   - Primitive / other → capture the value, then `_delete`.
///
/// koffi auto-encodes JS objects into temp buffers when passing to
/// struct-pointer params, so `lib.Az<Outer>_delete(_ret)` works
/// even though `_ret` is a JS object rather than a raw pointer.
fn emit_node_option_result_body(b: &mut CodeBuilder, info: &NodeOptResultInfo, ir: &CodegenIR) {
    let outer_delete = if node_has_delete(&info.outer_name, ir) {
        format!("lib.Az{}_delete(_ret);", info.outer_name)
    } else {
        String::new()
    };
    let tag_path = if info.kind == "Option" {
        "_ret.Some.tag"
    } else {
        "_ret.Ok.tag"
    };
    let payload_path = if info.kind == "Option" {
        "_ret.Some.payload"
    } else {
        "_ret.Ok.payload"
    };

    if info.kind == "Result" {
        // Err branch raises before delete (so the user can inspect
        // the Err payload if they catch). Delete still happens.
        b.line(&format!("if ({} !== 0) {{", tag_path));
        b.indent();
        b.line(&format!(
            "const _errMsg = '{} unwrap on Err: ' + JSON.stringify(_ret.Err.payload, (_k, _v) => typeof _v === 'bigint' ? _v.toString() : _v);",
            info.outer_name
        ));
        if !outer_delete.is_empty() {
            b.line(&outer_delete);
        }
        b.line("throw new Error(_errMsg);");
        b.dedent();
        b.line("}");
    } else {
        // Option: tag 0 = None → return null + delete.
        b.line(&format!("if ({} === 0) {{", tag_path));
        b.indent();
        if !outer_delete.is_empty() {
            b.line(&outer_delete);
        }
        b.line("return null;");
        b.dedent();
        b.line("}");
    }

    let payload_wrapper = node_wrapper_class_for(&info.payload_ty, ir);
    if node_payload_is_string(&info.payload_ty, ir) {
        // AzString payload — decode into a JS string, then delete the
        // outer to free the buffer.
        b.line(&format!("const __out = _azStringDecode({});", payload_path));
        if !outer_delete.is_empty() {
            b.line(&outer_delete);
        }
        b.line("return __out;");
    } else if let (Some(class), true) = (payload_wrapper, node_has_clone(&info.payload_ty, ir)) {
        // Wrapper-class payload — clone for an independent
        // allocation, then delete the outer (drops the original
        // payload's heap allocations).
        b.line(&format!(
            "const __cloned = lib.{}({});",
            node_clone_fn(&info.payload_ty, ir).unwrap_or_default(),
            payload_path
        ));
        if !outer_delete.is_empty() {
            b.line(&outer_delete);
        }
        b.line(&format!("return new {}(__cloned);", class));
    } else {
        // Primitive / non-cloneable: capture before delete (the
        // value is by-value-decoded, but we capture defensively).
        b.line(&format!("const __val = {};", payload_path));
        if !outer_delete.is_empty() {
            b.line(&outer_delete);
        }
        b.line("return __val;");
    }
}

/// Emit the post-call ownership bookkeeping shared by every method
/// shape: consume by-value wrapper args, and — when the receiver is
/// `self` by value — unregister `this` and null its `_ptr`.
fn emit_consume_lines(
    b: &mut CodeBuilder,
    consumed_args: &[String],
    receiver_consumed: bool,
    class: &str,
    has_delete: bool,
) {
    for n in consumed_args {
        b.line(&format!("_consume({});", n));
    }
    if receiver_consumed {
        if has_delete {
            b.line(&format!("{}._registry.unregister(this);", class));
        }
        b.line("this._ptr = null;");
    }
}

fn emit_instance_method(
    b: &mut CodeBuilder,
    f: &FunctionDef,
    class: &str,
    has_delete: bool,
    ir: &CodegenIR,
) {
    let method = js_method_name(&f.method_name);
    let user_args = user_args(f);
    let params = render_params(&user_args);
    let call_args = render_call_args(&user_args, ir);
    // `self` by value: the C call moves the struct out of `_ptr`.
    let receiver_consumed = f
        .args
        .iter()
        .find(|a| f.is_receiver_arg(a))
        .map(|a| matches!(a.ref_kind, ArgRefKind::Owned))
        .unwrap_or(false);
    let consumed_args = consumed_wrapper_args(&user_args, ir);
    // Phase I.5.4 (Node): Option/Result auto-unwrap at the wrapper
    // boundary. Detect by variant-shape — same predicate the
    // JVM/Ruby/Lua bindings use. Inline the extraction so each call
    // site can call the per-type `_delete` (and per-payload `_clone`
    // for wrapper payloads).
    let opt_or_result_info = classify_option_result_node(f, ir);
    let return_wrapper = f
        .return_type
        .as_deref()
        .and_then(|rt| node_wrapper_class_for(rt, ir));

    if !f.doc.is_empty() {
        b.line("/**");
        for d in &f.doc {
            b.line(&format!(" * {}", jsdoc_escape(d)));
        }
        b.line(&format!(
            " * Wraps `lib.{}` with `this` bound as the receiver.",
            f.c_name
        ));
        b.line(" */");
    }
    b.line(&format!("{}({}) {{", method, params));
    b.indent();
    emit_callback_register_lines(b, f, &user_args);
    // A by-value receiver is MOVED into the call: `_moveArg` hands over a
    // deep copy when `this` is a field view (the parent keeps its bytes).
    let receiver_expr = if receiver_consumed {
        "_moveArg(this)"
    } else {
        "this._ptr"
    };
    let mut call = format!("lib.{}({}", f.c_name, receiver_expr);
    if !call_args.is_empty() {
        call.push_str(", ");
        call.push_str(&call_args);
    }
    call.push(')');

    if f.return_type.is_none() {
        // Side-effecting call. `&mut self` receivers are bound as
        // `_Inout_ T *` (functions.rs) so koffi writes the mutated
        // struct back into `_ptr`; returning `this` makes mutators
        // chainable. A consumed (`self` by value) receiver cannot be
        // returned, its `_ptr` is gone.
        b.line(&format!("{};", call));
        emit_consume_lines(b, &consumed_args, receiver_consumed, class, has_delete);
        if !receiver_consumed {
            b.line("return this;");
        }
    } else if let Some(info) = opt_or_result_info.as_ref() {
        b.line(&format!("const _ret = {};", call));
        emit_consume_lines(b, &consumed_args, receiver_consumed, class, has_delete);
        emit_node_option_result_body(b, info, ir);
    } else if let Some(wrapper) = return_wrapper {
        // By-value return of a wrapped type: the caller owns it.
        b.line(&format!("const _ret = {};", call));
        emit_consume_lines(b, &consumed_args, receiver_consumed, class, has_delete);
        b.line(&format!("return new {}(_ret);", wrapper));
    } else {
        b.line(&format!("const _ret = {};", call));
        emit_consume_lines(b, &consumed_args, receiver_consumed, class, has_delete);
        b.line("return _ret;");
    }

    b.dedent();
    b.line("}");
    b.blank();
}

fn emit_instance_alias(b: &mut CodeBuilder, f: &FunctionDef, alias: &str, class: &str) {
    // DeepCopy (`clone`) and DebugToString (`toString`) take only the
    // receiver on the C side. The IR spells that receiver arg
    // `instance`, which `user_args` doesn't filter (it only knows
    // `self` / the lowercased class name) — emitting it produced a
    // phantom `instance` parameter that was passed as an extra FFI arg
    // (harmless only because koffi ignores extras, and wrong on
    // Bun/Deno). Aliases are receiver-only by construction, so emit a
    // zero-parameter method that calls with just `this._ptr`.
    b.line(&format!(
        "/** Idiomatic alias dispatching to `lib.{}`. */",
        f.c_name
    ));
    b.line(&format!("{}() {{", alias));
    b.indent();
    let call = format!("lib.{}(this._ptr)", f.c_name);

    let returns_self = f
        .return_type
        .as_deref()
        .map(|r| r.trim() == f.class_name)
        .unwrap_or(false);

    if returns_self {
        // DeepCopy/Clone path: C returns a freshly-allocated copy,
        // self is unaffected. Wrap so callers get a Class instance.
        b.line(&format!("return new {}({});", class, call));
    } else if f.return_type.is_none() {
        b.line(&format!("{};", call));
    } else {
        b.line(&format!("return {};", call));
    }
    b.dedent();
    b.line("}");
    b.blank();
}

/// Return the JS identifiers of arguments that are consumed
/// (by-value, i.e. `ArgRefKind::Owned`) by the C call. The wrapper
/// class can't know at codegen time whether the user-supplied value
/// is a wrapper instance or a primitive; `_consume` no-ops on
/// primitives, so we emit the call unconditionally for every
/// owned-by-value arg — except `RefAny` args, which are never the
/// user's wrapper: `render_call_args` creates a fresh host-handle
/// RefAny from the user's JS value, and that value must stay intact.
fn consumed_wrapper_args(args: &[&FunctionArg], ir: &CodegenIR) -> Vec<String> {
    // A by-value RefAny is consumed too: `refanyCreate` hands over a RefAny
    // wrapper's own bytes (a plain JS value is not a wrapper: no-op).
    let _ = ir;
    args.iter()
        .filter(|a| matches!(a.ref_kind, ArgRefKind::Owned))
        .map(|a| js_arg_name(a))
        .collect()
}

/// Is `f` the 1-arg callback constructor that
/// [`layout_callback_factory_info`] matched for its class? Same
/// predicate as the shared helper's `create_func` scan (constructor /
/// static method, one arg carrying `callback_info` of the detected
/// wrapper kind, returns the class).
fn is_layout_callback_factory_fn(f: &FunctionDef, info: &LayoutCallbackFactoryInfo) -> bool {
    matches!(f.kind, FunctionKind::Constructor | FunctionKind::StaticMethod)
        && f.class_name == info.class_name
        && f.args.len() == 1
        && f.args[0]
            .callback_info
            .as_ref()
            .is_some_and(|c| c.callback_wrapper_name == info.callback_wrapper)
        && f.return_type.as_deref().map(str::trim) == Some(f.class_name.as_str())
}

/// Is `f` the constructor of a host-invoker callback wrapper struct
/// from its own raw fn-pointer typedef (`AzCallback_create(AzCallbackType)`,
/// `AzLayoutCallback_create(AzLayoutCallbackType)`)? For a JS function
/// the ctx-carrying constructor is `registerCallback(kind, fn)`; the
/// raw C entry would build `{cb, ctx: None}` and never reach JS.
fn is_own_wrapper_constructor(f: &FunctionDef) -> bool {
    matches!(f.kind, FunctionKind::Constructor | FunctionKind::StaticMethod)
        && f.args.len() == 1
        && f.args[0]
            .callback_info
            .as_ref()
            .is_some_and(|c| c.callback_wrapper_name == f.class_name)
        && f.return_type.as_deref().map(str::trim) == Some(f.class_name.as_str())
}

fn emit_static_factory(
    b: &mut CodeBuilder,
    f: &FunctionDef,
    class_name: &str,
    ir: &CodegenIR,
    factory_info: Option<&LayoutCallbackFactoryInfo>,
) {
    let method = js_method_name(&f.method_name);
    let user_args = user_args(f);
    let params = render_params(&user_args);

    if !f.doc.is_empty() {
        b.line("/**");
        for d in &f.doc {
            b.line(&format!(" * {}", jsdoc_escape(d)));
        }
        b.line(&format!(" * Wraps `lib.{}`.", f.c_name));
        b.line(" */");
    }

    // Layout-callback factory (`WindowCreateOptions.create(layoutFn)`):
    // register the JS function, then hand the whole `{cb, ctx}` wrapper to
    // the exported constructor. `lib.<name>` is bound to the `Struct` twin,
    // which takes that wrapper BY VALUE - so the context travels with it and
    // the binding does not have to know which field the callback lives in.
    // (It used to build the value from `_default()` and splice the struct
    // into an IR-derived field path, from a time when the C entry took a
    // bare fn pointer and would have dropped the host handle.)
    if let Some(info) = factory_info.filter(|i| is_layout_callback_factory_fn(f, i)) {
        let arg = js_arg_name(user_args[0]);
        b.line(&format!("static {}({}) {{", method, arg));
        b.indent();
        b.line(&format!(
            "const cb = registerCallback('{}', {});",
            info.callback_wrapper, arg
        ));
        b.line(&format!("return new {}(lib.{}(cb));", class_name, f.c_name));
        b.dedent();
        b.line("}");
        b.blank();
        return;
    }

    // `Callback.create(fn)` / `LayoutCallback.create(fn)`: the ctx-
    // carrying constructor for a JS function IS the host-invoker
    // registration.
    if is_own_wrapper_constructor(f) {
        let arg = js_arg_name(user_args[0]);
        if !f.doc.is_empty() {
            b.line("/**");
            for d in &f.doc {
                b.line(&format!(" * {}", jsdoc_escape(d)));
            }
            b.line(" */");
        }
        b.line(&format!("static {}({}) {{", method, arg));
        b.indent();
        b.line("// A JS function has no address the C ABI can call: the host-invoker");
        b.line("// table hands back the `{cb, ctx}` wrapper that routes calls to it.");
        b.line(&format!("if (typeof {} === 'function') {{", arg));
        b.indent();
        b.line(&format!(
            "return new {}(registerCallback('{}', {}));",
            class_name, f.class_name, arg
        ));
        b.dedent();
        b.line("}");
        b.line("// Already a native function pointer (from another binding, or from");
        b.line(&format!(
            "// `azul.__lib`): the C constructor `lib.{}` takes it as-is.",
            f.c_name
        ));
        b.line(&format!(
            "return new {}(lib.{}({}));",
            class_name, f.c_name, arg
        ));
        b.dedent();
        b.line("}");
        b.blank();
        return;
    }

    let call_args = render_call_args(&user_args, ir);
    // Any wrapper-typed owned-by-value arg has its bytes transferred
    // to Rust by the C call; the caller's JS wrapper would otherwise
    // double-drop on FinalizationRegistry sweep.
    let consumed_args = consumed_wrapper_args(&user_args, ir);
    let opt_or_result_info = classify_option_result_node(f, ir);
    let return_wrapper = f
        .return_type
        .as_deref()
        .and_then(|rt| node_wrapper_class_for(rt, ir));

    b.line(&format!("static {}({}) {{", method, params));
    b.indent();
    emit_callback_register_lines(b, f, &user_args);
    let call = format!("lib.{}({})", f.c_name, call_args);
    if f.return_type.is_none() {
        b.line(&format!("{};", call));
        emit_consume_lines(b, &consumed_args, false, class_name, false);
    } else if let Some(info) = opt_or_result_info.as_ref() {
        b.line(&format!("const _ret = {};", call));
        emit_consume_lines(b, &consumed_args, false, class_name, false);
        emit_node_option_result_body(b, info, ir);
    } else if let Some(wrapper) = return_wrapper {
        b.line(&format!("const _ret = {};", call));
        emit_consume_lines(b, &consumed_args, false, class_name, false);
        b.line(&format!("return new {}(_ret);", wrapper));
    } else {
        b.line(&format!("const _ret = {};", call));
        emit_consume_lines(b, &consumed_args, false, class_name, false);
        b.line("return _ret;");
    }
    b.dedent();
    b.line("}");
    b.blank();
}

/// For every arg whose IR `callback_info` is in the host-invoker
/// allowlist, emit the line that turns a plain JS function into what
/// the C entry point accepts:
///
/// - wrapper-struct arg (`on_click: ButtonOnClickCallback`; the binding links the `<c_name>Struct`
///   twin, see `managed_c_symbol`): `name = registerCallback('Kind', name);`
/// - raw typedef arg (`callback: CallbackType`) with no ctx-carrying C twin: a JS function cannot
///   be routed (the C side builds `{cb, ctx: None}` and the thunk finds no host handle), so passing
///   one throws a descriptive TypeError instead of a koffi "expected void *" or a silent no-op.
///   Native pointers still pass through.
fn emit_callback_register_lines(b: &mut CodeBuilder, f: &FunctionDef, args: &[&FunctionArg]) {
    for a in args {
        let Some(cb) = a.callback_info.as_ref() else {
            continue;
        };
        let wrapper = cb.callback_wrapper_name.as_str();
        let name = js_arg_name(a);
        if a.type_name.trim() == wrapper {
            b.line(&format!(
                "{n} = registerCallback('{w}', {n});",
                n = name,
                w = wrapper
            ));
        } else {
            b.line(&format!("if (typeof {} === 'function') {{", name));
            b.indent();
            b.line(&format!(
                "throw new TypeError('{}.{}: `{}` is a bare C function pointer ({}) at the C ABI; \
                 there is no ctx slot to route a JS function through. Pass a native pointer, or \
                 use an API that takes a {} struct.');",
                sanitize_export_name(&f.class_name),
                js_method_name(&f.method_name),
                name,
                ffi_type_name(&cb.callback_typedef_name),
                ffi_type_name(wrapper)
            ));
            b.dedent();
            b.line("}");
        }
    }
}

// ============================================================================
// Argument helpers
// ============================================================================

fn user_args(f: &FunctionDef) -> Vec<&FunctionArg> {
    f.args.iter().filter(|a| !f.is_receiver_arg(a)).collect()
}

fn render_params(args: &[&FunctionArg]) -> String {
    args.iter()
        .map(|a| js_arg_name(a))
        .collect::<Vec<_>>()
        .join(", ")
}

fn render_call_args(args: &[&FunctionArg], ir: &CodegenIR) -> String {
    use super::super::managed_lang_helpers::{borrowed_slice_items, VecItems};
    args.iter()
        .map(|a| {
            // Auto-string-conversion (type-driven; no method-name allow-
            // list): Owned `String` args route through `_azString` so
            // plain JS strings get converted to AzString in line. The
            // helper is a pass-through for already-AzString values.
            let n = js_arg_name(a);
            if is_az_string_owned_arg(a, ir) {
                return format!("_azString({n})", n = n);
            }
            // `RefAny` args: the user hands over any JS value; it is
            // stashed in the host-handle table and a fresh RefAny that
            // points at it is what crosses the FFI.
            if is_refany_type(&a.type_name, ir) {
                return format!("refanyCreate({n})", n = n);
            }
            // An Option takes `null` / `undefined` for None, or the value.
            if matches!(a.ref_kind, ArgRefKind::Owned) {
                if let Some(o) = node_option(&a.type_name, ir) {
                    return o.into_raw(&n);
                }
            }
            // A borrowed slice (`U8VecRef`, `TessellatedSvgNodeVecRef`): the
            // user passes a list, `_sliceIn` builds the `{ ptr, len }` view.
            let slice = match borrowed_slice_items(a, ir) {
                Some(VecItems::Prim(p)) => Some(map_type_to_koffi(&p, ir)),
                Some(VecItems::Wrapper(c)) => Some(ffi_type_name(&c)),
                _ => None,
            };
            if let Some(ffi) = slice {
                return format!("_sliceIn({n}, '{ffi}')", n = n, ffi = ffi);
            }
            // If the arg is a wrapper-class instance the user will pass
            // the wrapper directly; pull `._ptr` out so the FFI gets a
            // raw pointer. We use a permissive `?._ptr ?? value` guard
            // so primitives (numbers, booleans) pass through unchanged.
            // A by-value arg is MOVED: `_moveArg` is the same pass-through,
            // except that a field view hands over a deep copy (its bytes
            // belong to the parent struct; the caller `_consume`s the arg).
            if matches!(a.ref_kind, ArgRefKind::Owned) {
                return format!("_moveArg({n})", n = n);
            }
            format!("({n} && {n}._ptr !== undefined ? {n}._ptr : {n})", n = n)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// An Option mirror the JS surface shows as `null` / the value: its FFI
/// name, its wrapper class (an Option object is passed through as it is),
/// the function a non-null value goes through (`_azString`, `_moveArg`,
/// `_identity`) and the one that turns a Some's payload into what a getter
/// returns.
struct NodeOpt {
    ffi: String,
    class: Option<String>,
    map_in: &'static str,
    wrap_out: String,
}

fn node_option(t: &str, ir: &CodegenIR) -> Option<NodeOpt> {
    let payload = ir.option_payload(t.trim())?;
    if is_refany_type(payload, ir) || is_callback_wrapper(ir, payload) {
        return None;
    }
    node_option_any(t, ir)
}

/// [`node_option`] for every Option, a callback wrapper as its payload too: the shape a field
/// takes a payload in (`with({ createCallback: callback })`).
fn node_option_any(t: &str, ir: &CodegenIR) -> Option<NodeOpt> {
    let t = t.trim();
    let payload = ir.option_payload(t)?;
    let (map_in, wrap_out) = if ir
        .find_struct(payload)
        .is_some_and(|s| matches!(s.category, TypeCategory::String))
    {
        ("_azString", "_azStringDecode".to_string())
    } else if let Some(c) = node_wrapper_class_for(payload, ir) {
        ("_moveArg", format!("(p) => new {c}({c}._cloneRaw ? {c}._cloneRaw(p) : p)"))
    } else {
        ("_identity", "_identity".to_string())
    };
    Some(NodeOpt {
        ffi: ffi_type_name(t),
        class: node_wrapper_class_for(t, ir),
        map_in,
        wrap_out,
    })
}

impl NodeOpt {
    fn into_raw(&self, v: &str) -> String {
        format!(
            "_optIn({}, '{}', {}, {})",
            self.class.as_deref().unwrap_or("null"),
            self.ffi,
            v,
            self.map_in
        )
    }
}

/// Auto-string-conversion rule (mirrors Java/Kotlin/C#/Ruby): any Owned
/// arg of the IR's `String` type accepts a plain JS string at the
/// wrapper level. The call site routes the value through `_azString`
/// (emitted in the module preamble).
fn is_az_string_owned_arg(a: &FunctionArg, ir: &CodegenIR) -> bool {
    matches!(a.ref_kind, ArgRefKind::Owned)
        && ir
            .find_struct(a.type_name.trim())
            .is_some_and(|s| matches!(s.category, TypeCategory::String))
}

fn jsdoc_escape(s: &str) -> String {
    s.replace("*/", "* /")
}

#[cfg(test)]
#[path = "field_access_test.rs"]
mod field_access_tests;

#[cfg(test)]
#[path = "plain_values_test.rs"]
mod plain_values_tests;
