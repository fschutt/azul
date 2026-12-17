//! Idiomatic C# wrapper-class emission for the C# generator.
//!
//! For every IR struct that gets a wrapper class (the shared
//! `managed_lang_helpers::has_wrapper_class` rule: a `_delete` OR at least
//! one method in the C API) we emit a `public sealed class TypeName` that:
//!
//! - Holds the raw FFI struct (`AzTypeName`) by value in a private field
//! - Surfaces every non-trait method on `TypeName` as an idiomatic instance or static method that
//!   delegates to the underlying P/Invoke import
//! - When (and only when) the C API has `Az<TypeName>_delete`, implements `IDisposable` with a
//!   finalizer that calls it. Methods-only types (`CallbackInfo`, POD value types) own nothing
//!   and get neither.
//!
//! Ownership at method boundaries is keyed on `_delete` (see
//! [`is_owning_wrapper`]): owning types cross by-value call sites as
//! wrapper classes (consumed on transfer), value types as their raw
//! `Az*` structs. A method that returns a value type with a wrapper class
//! returns the class, so its methods can be called on the result
//! (`info.GetBounds().GetPhysicalSize()`); the class converts back to the
//! raw struct implicitly. Callback arguments handed in by the engine are
//! wrapped as *borrowed* (`__Borrow`) so their methods work and the
//! engine's bytes are never freed by the wrapper.
//!
//! Three more typed forms sit next to the literal ones. A function that
//! takes the core form of a callback and a `RefAny` (`ImageRef.Callback`)
//! also takes the typed delegate and any object. A function that takes a
//! borrowed read-only slice (`AzU8VecRef`, `AzTessellatedSvgNodeVecRef`)
//! also takes a C# array of the items. A field that holds a callback, or an
//! Option of one, has a `Set<Field><T>(HostInvoker.<Kind>WithData<T> fn)`
//! method. `FromList` of a Vec of a tagged union takes the native values.
//!
//! Callback registration is typed end to end: `Button.OnClick<T>(T, HostInvoker.ButtonOnClickCallbackWithData<T>)`,
//! `WindowCreateOptions.Create<T>(HostInvoker.LayoutCallbackWithData<T>)`, `App.Create<T>(T, AppConfig)`
//! are emitted for every method matching the shared IR detectors
//! (`smart_callback_setter_info`, `layout_callback_factory_info`,
//! `app_factory_info`) whenever `managed::typed_delegate_info` can plumb
//! the callback kind.
//!
//! Tagged-union enums get a separate, very minimal "discriminator hierarchy"
//! emitted by [`generate_union_hierarchies`]; for now this is intentionally
//! narrow (we expose the tag enum and a static factory per unit variant).
//! Full pattern-matching support can be expanded later without breaking
//! the surface area.

use std::collections::BTreeSet;

use anyhow::Result;

use super::{
    options::cs_option,
    super::{
        config::CodegenConfig,
        field_access::owning_record_fields,
        generator::CodeBuilder,
        ir::{
            ArgRefKind, CodegenIR, EnumDef, EnumVariantKind, FieldRefKind, FunctionArg,
            FunctionDef, FunctionKind, MonomorphizedKind, StructDef, TypeCategory, TypeTraits,
        },
        managed_host_invoker::{
            app_factory_info, callback_field_info, core_callback_arg, layout_callback_factory_info,
            managed_c_symbol, smart_callback_setter_info,
        },
        managed_lang_helpers::{
            borrowed_slice_items, has_delete_function, has_wrapper_class, vec_list_or_union,
            VecItems,
        },
    },
    derives, ffi_type_name, managed::typed_delegate_info_for_kind, map_type_to_csharp,
    sanitize_identifier, snake_to_pascal, types::ref_kind_field_type,
};

/// Phase I.5.2 (C#): how the wrapper method should idiomise an
/// `Option<T>` / `Result<T, E>` return. Mirrors the Java + Kotlin
/// `ReturnIdiom` enum (lang_java/wrappers.rs).
#[derive(Clone)]
enum ReturnIdiom {
    Plain,
    Option {
        payload_ty: String,
        ref_kind: FieldRefKind,
    },
    Result {
        payload_ty: String,
        ref_kind: FieldRefKind,
    },
}

fn classify_return(func: &FunctionDef, ir: &CodegenIR) -> ReturnIdiom {
    let Some(rt) = func.return_type.as_deref() else {
        return ReturnIdiom::Plain;
    };
    let rt = rt.trim();
    if let Some(ta) = ir.find_type_alias(rt) {
        if let Some(ref mono) = ta.monomorphized_def {
            if let MonomorphizedKind::TaggedUnion { ref variants, .. } = mono.kind {
                if variants.len() == 2 {
                    let none = variants.iter().find(|v| v.name == "None");
                    let some = variants.iter().find(|v| v.name == "Some");
                    if let (Some(_), Some(sv)) = (none, some) {
                        if let Some(ref pt) = sv.payload_type {
                            return ReturnIdiom::Option {
                                payload_ty: pt.clone(),
                                ref_kind: sv.payload_ref_kind,
                            };
                        }
                    }
                    let ok = variants.iter().find(|v| v.name == "Ok");
                    let err = variants.iter().find(|v| v.name == "Err");
                    if let (Some(ov), Some(_)) = (ok, err) {
                        if let Some(ref pt) = ov.payload_type {
                            return ReturnIdiom::Result {
                                payload_ty: pt.clone(),
                                ref_kind: ov.payload_ref_kind,
                            };
                        }
                    }
                }
            }
        }
    }
    if let Some(e) = ir.find_enum(rt) {
        if e.variants.len() == 2 {
            let none = e.variants.iter().find(|v| v.name == "None");
            let some = e.variants.iter().find(|v| v.name == "Some");
            if let (Some(_), Some(sv)) = (none, some) {
                if let EnumVariantKind::Tuple(types) = &sv.kind {
                    if types.len() == 1 {
                        return ReturnIdiom::Option {
                            payload_ty: types[0].0.clone(),
                            ref_kind: types[0].1,
                        };
                    }
                }
            }
            let ok = e.variants.iter().find(|v| v.name == "Ok");
            let err = e.variants.iter().find(|v| v.name == "Err");
            if let (Some(ov), Some(_)) = (ok, err) {
                if let EnumVariantKind::Tuple(types) = &ov.kind {
                    if types.len() == 1 {
                        return ReturnIdiom::Result {
                            payload_ty: types[0].0.clone(),
                            ref_kind: types[0].1,
                        };
                    }
                }
            }
        }
    }
    ReturnIdiom::Plain
}

/// A wrapper class that OWNS native resources: it exists (shared
/// `has_wrapper_class`) and the C API has `Az<T>_delete`. This is the
/// predicate for ownership transfer at method boundaries — owning types
/// are passed/returned as wrapper classes (consumed on by-value
/// transfer), while methods-only value types (`ColorU`, `NodeId`, …)
/// cross as their raw `Az*` structs, exactly like in C.
pub(super) fn is_owning_wrapper(type_name: &str, ir: &CodegenIR) -> bool {
    has_wrapper_class(type_name, ir) && has_delete_function(type_name, ir)
}

/// Map a payload's raw C# field type to the user-visible display type.
/// AzString → `string`; AzX with wrapper → `X`; else passthrough.
fn payload_display_cs(raw: &str, ir: &CodegenIR) -> String {
    if let Some(unprefixed) = raw.strip_prefix("Az") {
        if let Some(s) = ir.find_struct(unprefixed) {
            if matches!(s.category, TypeCategory::String) {
                return "string".to_string();
            }
        }
        if is_owning_wrapper(unprefixed, ir) {
            return unprefixed.to_string();
        }
    }
    raw.to_string()
}

fn is_az_string_cs(raw: &str, ir: &CodegenIR) -> bool {
    let Some(unprefixed) = raw.strip_prefix("Az") else {
        return false;
    };
    ir.find_struct(unprefixed)
        .map(|s| matches!(s.category, TypeCategory::String))
        .unwrap_or(false)
}

/// Build a `NativeMethods.Az<OptionT>_delete(...)` invocation that
/// frees the C-ABI-allocated Option/Result struct. C# requires a
/// heap-copy pointer (no `__ret.Pointer` accessor on the bare value-
/// type struct), so we marshal-out + free. None when no _delete
/// export exists in the IR.
fn format_option_delete_block_cs(option_type_name: &str, ir: &CodegenIR) -> Option<String> {
    use super::super::ir::FunctionKind;
    let has_delete = ir.functions_for_class(option_type_name)
        .any(|f| matches!(f.kind, FunctionKind::Delete));
    if !has_delete {
        return None;
    }
    let ffi_name = ffi_type_name(option_type_name);
    // Returns a `{ ... }`-scoped block (single line) so multiple
    // emit_delete calls in the same method body don't collide on
    // local-variable names. The block marshals __ret to a heap-
    // copy IntPtr, calls _delete, frees the heap copy.
    Some(format!(
        "{{ var __del_ptr = \
         global::System.Runtime.InteropServices.Marshal.AllocHGlobal(global::System.Runtime.InteropServices.\
         Marshal.SizeOf<{ffi}>()); global::System.Runtime.InteropServices.Marshal.StructureToPtr(__ret, \
         __del_ptr, false); NativeMethods.{ffi}_delete(__del_ptr); \
         global::System.Runtime.InteropServices.Marshal.FreeHGlobal(__del_ptr); }}",
        ffi = ffi_name,
    ))
}

fn format_clone_call_cs(payload_type_name: &str, ir: &CodegenIR) -> Option<String> {
    use super::super::ir::FunctionKind;
    let has_clone = ir.functions_for_class(payload_type_name)
        .any(|f| matches!(f.kind, FunctionKind::DeepCopy));
    if !has_clone {
        return None;
    }
    let ffi_name = ffi_type_name(payload_type_name);
    // The clone fn takes an IntPtr; the caller marshals the payload
    // first. We return the bare method name.
    Some(format!("NativeMethods.{}_clone", ffi_name))
}

/// Emit the body of an `Option<T>` return for C#. `__ret` (the AzOption
/// FFI struct value) has already been declared.
fn emit_cs_option_body(
    builder: &mut CodeBuilder,
    raw_payload_cs: &str,
    option_type_name: &str,
    ir: &CodegenIR,
) {
    let delete_block = format_option_delete_block_cs(option_type_name, ir);
    let emit_delete = |b: &mut CodeBuilder| {
        if let Some(block) = delete_block.as_ref() {
            b.line(block);
        }
    };
    if is_az_string_cs(raw_payload_cs, ir) {
        builder.line("var __nv = __ret.AsNullable();");
        builder.line("if (__nv == null) {");
        builder.indent();
        emit_delete(builder);
        builder.line("return null;");
        builder.dedent();
        builder.line("}");
        builder.line("var __azs = __nv.Value;");
        builder.line("var __vp = __azs.vec.ptr;");
        builder.line("var __vl = (long)__azs.vec.len.ToUInt64();");
        builder.line("string __out;");
        builder.line("if (__vp == global::System.IntPtr.Zero || __vl <= 0) {");
        builder.indent();
        builder.line("__out = \"\";");
        builder.dedent();
        builder.line("} else {");
        builder.indent();
        builder.line("var __bytes = new byte[__vl];");
        builder.line("global::System.Runtime.InteropServices.Marshal.Copy(__vp, __bytes, 0, (int)__vl);");
        builder.line("__out = global::System.Text.Encoding.UTF8.GetString(__bytes);");
        builder.dedent();
        builder.line("}");
        emit_delete(builder);
        builder.line("return __out;");
        return;
    }
    if let Some(unprefixed) = raw_payload_cs.strip_prefix("Az") {
        if is_owning_wrapper(unprefixed, ir) {
            let clone_call = format_clone_call_cs(unprefixed, ir);
            builder.line("var __nv = __ret.AsNullable();");
            builder.line("if (__nv == null) {");
            builder.indent();
            emit_delete(builder);
            builder.line("return null;");
            builder.dedent();
            builder.line("}");
            if let Some(ref clone) = clone_call {
                // Allocate a temp pointer for the payload, clone via
                // C ABI, wrap the clone, then drop the Option.
                builder.line(&format!(
                    "var __nv_ptr = \
                     global::System.Runtime.InteropServices.Marshal.AllocHGlobal(global::System.Runtime.\
                     InteropServices.Marshal.SizeOf<{}>());",
                    raw_payload_cs
                ));
                builder.line(&"global::System.Runtime.InteropServices.Marshal.StructureToPtr(__nv.Value, __nv_ptr, \
                     false);".to_string());
                builder.line(&format!("var __cloned = {}(__nv_ptr);", clone));
                builder.line("global::System.Runtime.InteropServices.Marshal.FreeHGlobal(__nv_ptr);");
                emit_delete(builder);
                builder.line(&format!("return new {}(__cloned);", unprefixed));
            } else {
                builder.line(&format!("return new {}(__nv.Value);", unprefixed));
            }
            return;
        }
    }
    builder.line("var __opt = __ret.AsNullable();");
    emit_delete(builder);
    builder.line("return __opt;");
}

fn emit_cs_result_body(
    builder: &mut CodeBuilder,
    raw_payload_cs: &str,
    result_type_name: &str,
    ir: &CodegenIR,
) {
    let delete_block = format_option_delete_block_cs(result_type_name, ir);
    let emit_delete = |b: &mut CodeBuilder| {
        if let Some(block) = delete_block.as_ref() {
            b.line(block);
        }
    };
    if is_az_string_cs(raw_payload_cs, ir) {
        builder.line("var __azs = __ret.Unwrap();");
        builder.line("var __vp = __azs.vec.ptr;");
        builder.line("var __vl = (long)__azs.vec.len.ToUInt64();");
        builder.line("string __out;");
        builder.line("if (__vp == global::System.IntPtr.Zero || __vl <= 0) {");
        builder.indent();
        builder.line("__out = \"\";");
        builder.dedent();
        builder.line("} else {");
        builder.indent();
        builder.line("var __bytes = new byte[__vl];");
        builder.line("global::System.Runtime.InteropServices.Marshal.Copy(__vp, __bytes, 0, (int)__vl);");
        builder.line("__out = global::System.Text.Encoding.UTF8.GetString(__bytes);");
        builder.dedent();
        builder.line("}");
        emit_delete(builder);
        builder.line("return __out;");
        return;
    }
    if let Some(unprefixed) = raw_payload_cs.strip_prefix("Az") {
        if is_owning_wrapper(unprefixed, ir) {
            let clone_call = format_clone_call_cs(unprefixed, ir);
            builder.line("var __u = __ret.Unwrap();");
            if let Some(ref clone) = clone_call {
                builder.line(&format!(
                    "var __u_ptr = \
                     global::System.Runtime.InteropServices.Marshal.AllocHGlobal(global::System.Runtime.\
                     InteropServices.Marshal.SizeOf<{}>());",
                    raw_payload_cs
                ));
                builder.line(
                    "global::System.Runtime.InteropServices.Marshal.StructureToPtr(__u, __u_ptr, false);",
                );
                builder.line(&format!("var __cloned = {}(__u_ptr);", clone));
                builder.line("global::System.Runtime.InteropServices.Marshal.FreeHGlobal(__u_ptr);");
                emit_delete(builder);
                builder.line(&format!("return new {}(__cloned);", unprefixed));
            } else {
                builder.line(&format!("return new {}(__u);", unprefixed));
            }
            return;
        }
    }
    builder.line("var __u = __ret.Unwrap();");
    emit_delete(builder);
    builder.line("return __u;");
}

// ============================================================================
// Public entry points (called from mod.rs)
// ============================================================================

pub fn generate_wrappers(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Result<()> {
    builder.line("// --------------------------------------------------------------------------");
    builder.line("// Idiomatic IDisposable wrapper classes.");
    builder.line("// --------------------------------------------------------------------------");
    builder.blank();

    // Finalizer-thread delete affinity guard. .NET finalizers run on a
    // dedicated GC finalizer thread; Az*_delete has no cross-thread
    // teardown guarantee while the native event loop is pumping on the
    // main thread (unlike Ruby/LuaJIT, whose GC finalizers run on the VM
    // thread, .NET genuinely crosses threads here). `App.Run` flips this
    // flag; `Dispose(false)` (the finalizer path) checks it and downgrades
    // a would-be cross-thread native delete to a leak-with-warning.
    // Proper deferred-delete draining on the main thread needs dll-side
    // cooperation (a lock-free delete queue drained by the event loop) —
    // documented follow-up.
    builder.line(
        "/// <summary>Internal: tracks whether the native event loop (App.Run) is active, to keep \
         GC-finalizer-thread deletes from racing it.</summary>",
    );
    builder.line("internal static class __AzAppLoopState");
    builder.line("{");
    builder.indent();
    builder.line("internal static volatile bool Running;");
    builder.dedent();
    builder.line("}");
    builder.blank();

    emit_field_runtime(builder, ir);
    super::options::emit_option_bridge(builder, ir);

    // `App.run(window)` blocks inside the native event loop for the app's
    // lifetime, which `Dispose(false)` has to know about (see
    // `__AzAppLoopState`). Which methods those are comes from the shared
    // app-factory shape — the app class' methods that hand it a
    // window-options struct — so nothing here keys on a symbol name. That
    // set is wider than the blocking method alone (`add_window` is in it
    // too), which is why the emitted guard saves and restores the flag
    // instead of clearing it: marking a short call is at worst a leaked
    // finalization, clearing the flag under a running loop would not be.
    let event_loop_methods: BTreeSet<String> = app_factory_info(ir)
        .map(|a| a.window_methods.iter().map(|(c, _, _)| c.clone()).collect())
        .unwrap_or_default();

    for s in &ir.structs {
        if !should_emit_wrapper(s, ir, config) {
            continue;
        }
        emit_wrapper_class(builder, s, ir, config, &event_loop_methods);
    }

    // Tagged unions with methods of their own. A union crosses the C ABI
    // as a value, so the shared struct rule gives it no class and nothing
    // ever reached `AzInstant_now` or `AzSvgPathElement_getBounds`.
    for e in &ir.enums {
        if !should_emit_enum_wrapper(e, ir, config) {
            continue;
        }
        emit_enum_wrapper_class(builder, e, ir, config, &event_loop_methods);
    }

    Ok(())
}

pub fn generate_union_hierarchies(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Result<()> {
    let mut emitted_header = false;

    for e in &ir.enums {
        if !should_emit_union_hierarchy(e, config) {
            continue;
        }

        if !emitted_header {
            builder.line(
                "// --------------------------------------------------------------------------",
            );
            builder.line("// Tagged-union convenience helpers (static factories per variant).");
            builder.line(
                "// --------------------------------------------------------------------------",
            );
            // A variant literally named `Main` yields a static factory
            // `Main()`, which the C# compiler reports as a non-entry-point
            // (CS0028) in every executable project. It is an ordinary
            // factory; scope the suppression to this section.
            builder.line("#pragma warning disable CS0028");
            builder.blank();
            emitted_header = true;
        }

        emit_union_helper(builder, e, ir);
    }

    if emitted_header {
        builder.line("#pragma warning restore CS0028");
        builder.blank();
    }

    Ok(())
}

// ============================================================================
// Wrapper inclusion filter
// ============================================================================

/// Per-target inclusion on top of the shared wrapper-class rule. Every
/// other "does a wrapper class exist" question in this file and in
/// managed.rs goes through the same `has_wrapper_class`.
fn should_emit_wrapper(s: &StructDef, ir: &CodegenIR, config: &CodegenConfig) -> bool {
    if !config.should_include_type(&s.name) {
        return false;
    }
    if has_wrapper_class(&s.name, ir) {
        return true;
    }
    // A type whose whole API is constructors and static factories
    // (`LayoutSize::zero`, `MsgBox::ok`) has neither a `_delete` nor an
    // instance method, so the shared rule gives it no class — and then
    // nothing reaches those exports. It still has no `_delete`, so
    // `is_owning_wrapper` stays false and no call site changes shape: the
    // class is pure added surface for its statics.
    if !can_host_wrapper(s.category, &s.generic_params) {
        return false;
    }
    ir.functions_for_class(&s.name)
        .any(|f| f.kind.is_api_function())
}

/// A tagged union with api.json methods of its own. The class hosts those
/// (and the type's derives); the per-variant factories stay in the
/// `<Name>Helpers` class they have always lived in.
fn should_emit_enum_wrapper(e: &EnumDef, ir: &CodegenIR, config: &CodegenConfig) -> bool {
    if !config.should_include_type(&e.name) || !e.is_union {
        return false;
    }
    if !can_host_wrapper(e.category, &e.generic_params) {
        return false;
    }
    ir.functions_for_class(&e.name)
        .any(|f| f.kind.is_api_function())
}

/// Categories that never get a wrapper class: the same set the shared
/// `has_wrapper_class` excludes. A recursive type has no by-value C#
/// shape, a borrowed slice must not be handed an owner, a
/// destructor/clone type is memory-management plumbing, and a generic
/// template only exists monomorphized.
fn can_host_wrapper(category: TypeCategory, generic_params: &[String]) -> bool {
    generic_params.is_empty()
        && !matches!(
            category,
            TypeCategory::Recursive
                | TypeCategory::VecRef
                | TypeCategory::DestructorOrClone
                | TypeCategory::GenericTemplate
        )
}

fn should_emit_union_hierarchy(e: &EnumDef, config: &CodegenConfig) -> bool {
    if !config.should_include_type(&e.name) {
        return false;
    }
    if !e.generic_params.is_empty() {
        return false;
    }
    if matches!(
        e.category,
        TypeCategory::Recursive | TypeCategory::GenericTemplate | TypeCategory::DestructorOrClone
    ) {
        return false;
    }
    e.is_union
}

// ============================================================================
// Wrapper class emission
// ============================================================================

/// Phase I.1.5 (C#): Vec-shape detector. Same as Haskell H.3 / Java
/// I.1.2 / Kotlin I.1.3.
fn detect_vec_elem_type_cs(s: &StructDef) -> Option<String> {
    if !crate::codegen::v2::ir::is_vec_field_count(s.fields.iter().map(|f| f.name.as_str())) {
        return None;
    }
    if s.fields[0].name != "ptr" || s.fields[1].name != "len" || s.fields[2].name != "cap" {
        return None;
    }
    if s.fields[1].type_name.trim() != "usize" || s.fields[2].type_name.trim() != "usize" {
        return None;
    }
    let raw = s.fields[0].type_name.trim();
    let elem = raw
        .strip_prefix("*mut ")
        .or_else(|| raw.strip_prefix("*const "))
        .map(str::trim)
        .unwrap_or(raw);
    if elem.is_empty() {
        return None;
    }
    Some(elem.to_string())
}

/// Storage common to every wrapper class: the FFI value it holds, the
/// disposal flags, the `Raw` accessor and the internal wrapping
/// constructor.
fn emit_wrapper_storage(
    builder: &mut CodeBuilder,
    class_name: &str,
    ffi_name: &str,
    has_delete: bool,
) {
    // Storage, disposal flag and (owning types only) the borrowed flag
    // set by `__Borrow` for engine-owned bytes.
    //
    // An owning class can also be a VIEW of a field of its parent
    // (`opts.WindowState` is the `window_state` bytes inside `opts`, so
    // `opts.WindowState.Title = "x"` reaches `opts`). `_inner` is then a
    // ref-returning property: every member reads and writes through it
    // unchanged, and a view's `_inner` is the parent's field.
    if has_delete {
        builder.line(&format!("private {} __store;", ffi_name));
        builder.line(&format!("private __AzRef<{}> __view;", ffi_name));
        builder.line(
            "/// <summary>The FFI value: this object's own storage, or the parent's field when \
             this object is a view.</summary>",
        );
        builder.line(&format!("private ref {} _inner", ffi_name));
        builder.line("{");
        builder.indent();
        builder.line("get");
        builder.line("{");
        builder.indent();
        builder.line("if (__view != null) return ref __view();");
        builder.line("return ref __store;");
        builder.dedent();
        builder.line("}");
        builder.dedent();
        builder.line("}");
    } else {
        builder.line(&format!("private {} _inner;", ffi_name));
    }
    builder.line("private bool _disposed;");
    if has_delete {
        builder.line("private bool _borrowed;");
    }
    builder.blank();

    // `Raw` accessor: returns the underlying FFI struct by value.
    // `public` so external assemblies (PowerShell scripts importing
    // the Azul module) can extract the raw struct when handing it to
    // a layout callback return.
    //
    // Disposed/consumed guard: after Dispose() the struct's heap
    // pointers are freed, and after __Consume() ownership moved to the
    // native side — handing `_inner` out in either state invites a
    // double-free (e.g. passing the same wrapper to two consuming call
    // sites). All codegen-emitted call sites read `Raw` BEFORE calling
    // `__Consume()`, so the guard only fires on genuine use-after-
    // dispose/-consume. Same exception shape as the method-entry guard
    // in `emit_wrapper_method`.
    builder.line(&"/// <summary>Returns the underlying FFI struct by value. Throws <see \
         cref=\"ObjectDisposedException\"/> if this wrapper was already disposed or consumed \
         (ownership transferred to the native side).</summary>".to_string());
    builder.line(&format!("public {} Raw", ffi_name));
    builder.line("{");
    builder.indent();
    builder.line("get");
    builder.line("{");
    builder.indent();
    builder.line(
        "if (_disposed) throw new ObjectDisposedException(nameof(_inner), \"wrapper already \
         disposed or consumed; its native data is no longer owned by this object\");",
    );
    builder.line("return _inner;");
    builder.dedent();
    builder.line("}");
    builder.dedent();
    builder.line("}");
    builder.blank();
    builder.line("/// <summary>Wrap an existing raw FFI struct (takes ownership).</summary>");
    builder.line(&format!(
        "internal {}({} inner) {{ {} = inner; }}",
        class_name,
        ffi_name,
        if has_delete { "__store" } else { "_inner" }
    ));
    builder.blank();
    if !has_delete {
        // A plain struct (`ChartPoint`, `ColorU`) crosses into a method as its raw value, and its
        // builders return this class: the conversion lets the class stand where the raw value goes.
        builder.line(
            "/// <summary>The raw value, where a method takes the plain struct.</summary>",
        );
        builder.line(&format!(
            "public static implicit operator {}({} wrapper) => wrapper.Raw;",
            ffi_name, class_name
        ));
        builder.blank();
    }
}

fn emit_wrapper_class(
    builder: &mut CodeBuilder,
    s: &StructDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    event_loop_methods: &BTreeSet<String>,
) {
    let has_delete = has_delete_function(&s.name, ir);
    let class_name = sanitize_class_name(&s.name);
    let ffi_name = ffi_type_name(&s.name);

    if !s.doc.is_empty() {
        for d in &s.doc {
            builder.line(&format!("/// <summary>{}</summary>", xml_escape(d)));
        }
    }

    // Phase I.1.5 (C#): when the struct is a Vec with a wrapper-class
    // element, declare `IEnumerable<T>` so `foreach (var x in vec)`
    // works.
    let vec_elem_type = detect_vec_elem_type_cs(s);
    let vec_elem_has_wrapper = |elem: &str| -> bool { is_owning_wrapper(elem, ir) };
    let mut extra_iface = match &vec_elem_type {
        Some(elem) if vec_elem_has_wrapper(elem) => {
            format!(
                ", global::System.Collections.Generic.IEnumerable<{}>",
                sanitize_class_name(elem)
            )
        }
        _ => String::new(),
    };
    if derives::ordering_fn(ir, config, &s.name).is_some() {
        extra_iface.push_str(&format!(", global::System.IComparable<{}>", class_name));
    }

    builder.line(&format!(
        "{}",
        if has_delete { format!("public sealed class {} : global::System.IDisposable{}", class_name, extra_iface) } else { format!("public sealed class {}{}", class_name, if extra_iface.is_empty() { "".to_string() } else { format!(" : {}", &extra_iface[2..]) }) }
    ));
    builder.line("{");
    builder.indent();

    emit_wrapper_storage(builder, &class_name, &ffi_name, has_delete);

    // Typed smart builders: `<Event><T>(T data, HostInvoker.<Kind>WithData<T> fn)`
    // for every `with_on_*(self, RefAny, <CallbackWrapperStruct>)` method
    // (shared detector), provided managed.rs emits the typed delegate for
    // that kind. There is deliberately NO `(object, Delegate)` overload:
    // since C# 10 any method group converts to `System.Delegate`, so such
    // an overload would silently accept a wrong signature and fail at
    // event time. With only the typed overload a mismatch is a compile
    // error. Kinds without a typed delegate keep the literal
    // `With<Event>(RefAny, <Kind>Callback)` method only.
    for func in ir.functions_for_class(&s.name) {
        let Some((smart_snake, wrapper_kind)) = smart_callback_setter_info(func) else {
            continue;
        };
        let Some(typed) = typed_delegate_info_for_kind(&wrapper_kind, ir) else {
            continue;
        };
        let smart_pascal = super::snake_to_pascal(&smart_snake);
        let with_pascal = super::snake_to_pascal(&func.method_name);
        builder.line("/// <summary>");
        builder.line(&format!(
            "/// Strongly-typed builder for {}: `data` is handed to `fn` as `T` on every event;",
            with_pascal
        ));
        builder.line("/// RefAny wrapping and host-invoker registration happen internally.");
        builder.line("/// </summary>");
        builder.line(&format!(
            "public {} {}<T>(T data, HostInvoker.{} fn) where T : class",
            class_name,
            smart_pascal,
            typed.delegate_name()
        ));
        builder.line("{");
        builder.indent();
        builder.line("var __data = HostInvoker.RefanyCreate(data);");
        builder.line(&format!(
            "var __cb = HostInvoker.Register{}<T>(fn);",
            wrapper_kind
        ));
        builder.line(&format!(
            "return {}(new RefAny(__data), new {}(__cb));",
            with_pascal, wrapper_kind
        ));
        builder.dedent();
        builder.line("}");
        builder.blank();
    }

    // AzString gets a `ToString()` override that decodes the wrapped
    // UTF-8 bytes into a managed `string`. AzString's C-side layout
    // is `{ vec: AzU8Vec }`, AzU8Vec is `{ ptr, len, cap, destructor }`,
    // so we read `_inner.vec.ptr` and `_inner.vec.len` and copy out.
    // (`len` is `UIntPtr`; route through ToUInt64 for portability.)
    if matches!(s.category, TypeCategory::String) {
        builder
            .line("/// <summary>Decode the wrapped UTF-8 bytes into a managed string.</summary>");
        builder.line("public override string ToString()");
        builder.line("{");
        builder.indent();
        builder.line("if (_disposed) return \"\";");
        builder.line("var ptr = _inner.vec.ptr;");
        builder.line("var len = (long)_inner.vec.len.ToUInt64();");
        builder.line("if (ptr == global::System.IntPtr.Zero || len <= 0) return \"\";");
        builder.line("var bytes = new byte[len];");
        builder.line("global::System.Runtime.InteropServices.Marshal.Copy(ptr, bytes, 0, (int)len);");
        builder.line("return global::System.Text.Encoding.UTF8.GetString(bytes);");
        builder.dedent();
        builder.line("}");
        builder.blank();
    }

    // Typed smart factory `<Class>.Create<T>(HostInvoker.<Kind>WithData<T> fn)`
    // for every struct matching the shared layout-callback-factory shape
    // (a `_default` factory plus a `create(<Kind>Type)` constructor,
    // today `WindowCreateOptions`). The registered callback struct is
    // spliced into the `_default` value at the IR-discovered field path:
    // C# struct-field assignment is a byte copy, so intermediate structs
    // along the path are copied out, patched and re-assigned upwards.
    // Untyped `Create(Delegate)` is intentionally not emitted (see the
    // smart-builder note above); the literal `Create(Az<Kind>Type)` from
    // api.json remains for raw function-pointer users.
    if let Some(info) = layout_callback_factory_info(s, ir) {
        if let Some(typed) = typed_delegate_info_for_kind(&info.callback_wrapper, ir) {
            let wrapper_class = info.class_name.clone();
            builder.line("/// <summary>");
            builder.line(&format!(
                "/// Strongly-typed factory: registers `fn` as the {} and returns a default",
                info.callback_wrapper
            ));
            builder.line(&format!(
                "/// {} carrying it. `T` is the model type registered with the application \
                 factory (`App.Create&lt;T&gt;`).",
                wrapper_class
            ));
            builder.line("/// </summary>");
            builder.line(&format!(
                "public static {} Create<T>(HostInvoker.{} fn) where T : class",
                wrapper_class,
                typed.delegate_name()
            ));
            builder.line("{");
            builder.indent();
            builder.line(&format!(
                "var __cb = HostInvoker.Register{}<T>(fn);",
                info.callback_wrapper
            ));
            builder.line(&format!(
                "var __wco = NativeMethods.{}();",
                info.default_c_name
            ));
            emit_cs_field_path_splice(builder, "__wco", "__cb", &info.field_path);
            builder.line(&format!("return new {}(__wco);", wrapper_class));
            builder.dedent();
            builder.line("}");
            builder.blank();
        }
    }

    // Emit methods for each non-trait function on this class.
    for func in ir.functions_for_class(&s.name) {
        if func.kind.is_trait_function() {
            // Skip Delete/PartialEq/Cmp/Hash/Debug — Dispose() and overrides cover these.
            continue;
        }
        emit_wrapper_method(builder, &class_name, func, ir, event_loop_methods);
        emit_typed_data_callback_overload(builder, &class_name, func, ir);
        emit_core_callback_overload(builder, &class_name, func, ir);
        emit_slice_overload(builder, &class_name, func, ir);
    }

    emit_cs_record_create(builder, s, &class_name, &ffi_name, ir, config);

    // The struct's fields as properties (`opts.WindowState.Title = "x"`).
    emit_field_properties(builder, s, &class_name, ir, config);

    // Phase I.2 (C#): override Equals(object) + GetHashCode() routed
    // through the codegen-emitted `Az<X>_partialEq` / `Az<X>_hash`
    // exports when TypeTraits says they're supported.
    emit_cs_equals_hashcode_if_supported(builder, &s.name, &s.traits, &class_name, ir);

    // Phase I.3 (C#): override ToString() through Az<X>_toDbgString.
    emit_cs_to_string_if_supported(
        builder,
        &s.name,
        &s.traits,
        matches!(s.category, TypeCategory::String),
        ir,
    );

    // `IComparable<T>` through `Az<X>_cmp` / `_partialCmp`.
    emit_cs_comparable_if_supported(builder, &s.name, &class_name, ir, config);

    // Phase I.1.5 (C#): GetEnumerator() body for Vec wrappers.
    // Wrapper-element Vecs get IEnumerable<T>; primitive-element
    // Vecs get a bulk-copy `ToXxxArray()` sibling instead.
    if let Some(elem) = vec_elem_type.as_deref() {
        if vec_elem_has_wrapper(elem) {
            emit_cs_vec_enumerator(builder, s, elem, ir);
        } else {
            emit_cs_vec_primitive_array(builder, s, elem);
        }
        emit_cs_vec_from_list(builder, s, elem, ir, config);
    }

    // IDisposable boilerplate (only for owning types) + __Consume/__Borrow.
    emit_dispose_methods(builder, &class_name, &s.name, ir);

    // Typed application factory `Create<T>(T data, <Config> config)` for
    // the class matching the shared app-factory shape: a constructor
    // taking exactly (owned RefAny, owned struct-with-`_default`) plus a
    // window-taking method (`App.create(RefAny, AppConfig)` + `App.run`).
    // The model is wrapped into a host-handle RefAny and forwarded to the
    // literal constructor wrapper emitted above.
    if let Some(app) = app_factory_info(ir).filter(|a| a.class_name == s.name) {
        let config_class = sanitize_class_name(&app.config_type);
        let mut params = vec![String::new(); 2];
        params[app.data_arg_index] = "T data".to_string();
        params[app.config_arg_index] = format!("{} config", config_class);
        let mut args = vec![String::new(); 2];
        args[app.data_arg_index] = "new RefAny(HostInvoker.RefanyCreate(data))".to_string();
        args[app.config_arg_index] = "config".to_string();
        let ctor = ir
            .functions
            .iter()
            .find(|f| f.c_name == app.create_c_name)
            .map(|f| idiomatic_method_name(&f.method_name))
            .unwrap_or_else(|| "Create".to_string());
        builder.line("/// <summary>");
        builder.line(
            "/// Strongly-typed factory: wraps `data` into the RefAny that every callback \
             registered",
        );
        // `window_methods` is non-empty by construction, so the example
        // names the real window-options class rather than a guess.
        match app.window_methods.first() {
            Some((_, _, w)) => builder.line(&format!(
                "/// with the same model (e.g. through `{}.Create&lt;T&gt;`) receives as `T`.",
                w.class_name
            )),
            None => builder.line("/// with the same model receives as `T`."),
        }
        builder.line("/// </summary>");
        builder.line(&format!(
            "public static {} {}<T>({}) where T : class",
            class_name,
            ctor,
            params.join(", ")
        ));
        builder.line("{");
        builder.indent();
        builder.line(&format!("return {}({});", ctor, args.join(", ")));
        builder.dedent();
        builder.line("}");
        builder.blank();
    }

    builder.dedent();
    builder.line("}");
    builder.blank();
}

/// Wrapper class for a tagged union that carries api.json methods.
///
/// A union crosses the C ABI as a value, so the shared (struct-only)
/// `has_wrapper_class` rule gives it no class — and `AzInstant_now`,
/// `AzSvgPathElement_getBounds` and the other ~140 union methods had no
/// idiomatic caller at all. The class has the same shape as the struct
/// wrapper (private `_inner`, `Raw`, `__Consume` / `__Borrow`, `Dispose`
/// when the type has a `_delete`) and reuses the same emitters, but
/// `is_owning_wrapper` stays struct-only, so no generated signature
/// changes: this is added surface, not a moved one. Per-variant factories
/// stay in the `<Name>Helpers` class.
fn emit_enum_wrapper_class(
    builder: &mut CodeBuilder,
    e: &EnumDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    event_loop_methods: &BTreeSet<String>,
) {
    let has_delete = has_delete_function(&e.name, ir);
    let class_name = sanitize_class_name(&e.name);
    let ffi_name = ffi_type_name(&e.name);

    for d in &e.doc {
        builder.line(&format!("/// <summary>{}</summary>", xml_escape(d)));
    }

    let mut ifaces: Vec<String> = Vec::new();
    if has_delete {
        ifaces.push("global::System.IDisposable".to_string());
    }
    if derives::ordering_fn(ir, config, &e.name).is_some() {
        ifaces.push(format!("global::System.IComparable<{}>", class_name));
    }
    builder.line(&format!(
        "public sealed class {}{}",
        class_name,
        if ifaces.is_empty() {
            String::new()
        } else {
            format!(" : {}", ifaces.join(", "))
        }
    ));
    builder.line("{");
    builder.indent();

    emit_wrapper_storage(builder, &class_name, &ffi_name, has_delete);

    for func in ir.functions_for_class(&e.name) {
        // Trait functions are the overrides below; the variant
        // constructors are the `<Name>Helpers` factories.
        if func.kind.is_trait_function() || func.kind == FunctionKind::EnumVariantConstructor {
            continue;
        }
        emit_wrapper_method(builder, &class_name, func, ir, event_loop_methods);
        emit_typed_data_callback_overload(builder, &class_name, func, ir);
    }

    emit_cs_equals_hashcode_if_supported(builder, &e.name, &e.traits, &class_name, ir);
    emit_cs_to_string_if_supported(
        builder,
        &e.name,
        &e.traits,
        matches!(e.category, TypeCategory::String),
        ir,
    );
    emit_cs_comparable_if_supported(builder, &e.name, &class_name, ir, config);
    emit_dispose_methods(builder, &class_name, &e.name, ir);

    builder.dedent();
    builder.line("}");
    builder.blank();
}

/// Splice `value` into `root.<path>` where `path` walks nested by-value
/// structs: copy each intermediate out, assign the leaf, re-assign the
/// intermediates back up (a C# struct field read is a copy). Path
/// length 1 collapses to a single assignment.
fn emit_cs_field_path_splice(builder: &mut CodeBuilder, root: &str, value: &str, path: &[String]) {
    let depth = path.len();
    let var_for = |i: usize| -> String {
        if i == 0 {
            root.to_string()
        } else {
            format!("__lvl{}", i - 1)
        }
    };
    for (i, seg) in path.iter().enumerate().take(depth.saturating_sub(1)) {
        builder.line(&format!("var __lvl{} = {}.{};", i, var_for(i), seg));
    }
    let Some(leaf) = path.last() else {
        return;
    };
    builder.line(&format!("{}.{} = {};", var_for(depth - 1), leaf, value));
    for i in (0..depth.saturating_sub(1)).rev() {
        builder.line(&format!("{}.{} = __lvl{};", var_for(i), path[i], i));
    }
}

/// Phase I.2 (C#): override Equals(object) + GetHashCode() to route
/// through the codegen-emitted `Az<X>_partialEq` / `Az<X>_hash` C
/// exports when TypeTraits flags them. Pure type-driven.
fn emit_cs_equals_hashcode_if_supported(
    builder: &mut CodeBuilder,
    type_name: &str,
    traits: &TypeTraits,
    class_name: &str,
    ir: &CodegenIR,
) {
    let eq_sym = format!("Az{}_partialEq", type_name);
    let has_eq = traits.is_partial_eq && ir.has_function(&eq_sym);
    let hash_sym = format!("Az{}_hash", type_name);
    let has_hash = traits.is_hash && ir.has_function(&hash_sym);

    if has_eq {
        builder.line(&format!(
            "/// <summary>Equality routed through {}.</summary>",
            eq_sym
        ));
        // Plain `object` (not `object?`): PowerShell's Add-Type embeds this
        // C# without a `#nullable` context, so the nullable-reference
        // annotation `object?` trips CS8632. Mirrors managed.rs's handle-store
        // signatures. `dotnet`/csc accept plain `object` in both contexts.
        builder.line("public override bool Equals(object other)");
        builder.line("{");
        builder.indent();
        builder.line(&format!("if (other is not {} o) return false;", class_name));
        builder.line("if (_disposed || o._disposed) return false;");
        // The native helpers take `const Az<X>*`. We marshal _inner to a
        // heap copy (matching the same pattern other instance methods
        // use), call the helper, then free.
        builder.line(&format!(
            "var sz = global::System.Runtime.InteropServices.Marshal.SizeOf<Az{}>();",
            type_name
        ));
        builder.line("var aPtr = global::System.Runtime.InteropServices.Marshal.AllocHGlobal(sz);");
        builder.line("var bPtr = global::System.Runtime.InteropServices.Marshal.AllocHGlobal(sz);");
        builder.line("try");
        builder.line("{");
        builder.indent();
        builder.line("global::System.Runtime.InteropServices.Marshal.StructureToPtr(_inner, aPtr, false);");
        builder
            .line("global::System.Runtime.InteropServices.Marshal.StructureToPtr(o._inner, bPtr, false);");
        builder.line(&format!("return NativeMethods.{}(aPtr, bPtr);", eq_sym));
        builder.dedent();
        builder.line("}");
        builder.line("finally");
        builder.line("{");
        builder.indent();
        builder.line("global::System.Runtime.InteropServices.Marshal.FreeHGlobal(aPtr);");
        builder.line("global::System.Runtime.InteropServices.Marshal.FreeHGlobal(bPtr);");
        builder.dedent();
        builder.line("}");
        builder.dedent();
        builder.line("}");
        builder.blank();
    }

    if has_hash {
        builder.line(&format!(
            "/// <summary>Hash routed through {}.</summary>",
            hash_sym
        ));
        builder.line("public override int GetHashCode()");
        builder.line("{");
        builder.indent();
        builder.line("if (_disposed) return 0;");
        builder.line(&format!(
            "var sz = global::System.Runtime.InteropServices.Marshal.SizeOf<Az{}>();",
            type_name
        ));
        builder.line("var p = global::System.Runtime.InteropServices.Marshal.AllocHGlobal(sz);");
        builder.line("try");
        builder.line("{");
        builder.indent();
        builder.line("global::System.Runtime.InteropServices.Marshal.StructureToPtr(_inner, p, false);");
        builder.line(&format!("var h = NativeMethods.{}(p);", hash_sym));
        builder.line("return (int)(h ^ (h >> 32));");
        builder.dedent();
        builder.line("}");
        builder.line("finally { global::System.Runtime.InteropServices.Marshal.FreeHGlobal(p); }");
        builder.dedent();
        builder.line("}");
        builder.blank();
    } else if has_eq {
        // Equals compares VALUES (the C `_partialEq`) and the type has no C
        // `_hash`: equal values must hash equal, so the only hash that keeps
        // the contract is a constant (the struct's own hash includes its
        // pointers, which differ between two equal values).
        builder.line("/// <summary>Constant: equal values must hash equal, and the type has no value hash.</summary>");
        builder.line("public override int GetHashCode() => 0;");
        builder.blank();
    }
}

/// Phase I.3 (C#): override ToString() through Az<X>_toDbgString.
fn emit_cs_to_string_if_supported(
    builder: &mut CodeBuilder,
    type_name: &str,
    traits: &TypeTraits,
    is_string_type: bool,
    ir: &CodegenIR,
) {
    if is_string_type {
        // The string wrapper's own ToString() decodes the UTF-8 bytes.
        return;
    }
    let dbg_sym = format!("Az{}_toDbgString", type_name);
    let has_dbg = traits.is_debug && ir.has_function(&dbg_sym);
    if !has_dbg {
        return;
    }
    // Skip when the user-facing surface already defines `ToString()`
    // (e.g. `AzUrl_toString` / `AzJson_toString` map to `Url.ToString` /
    // `Json.ToString`). Avoid CS0111 duplicate-member errors.
    if ir.functions_for_class(type_name)
        .any(|f| idiomatic_method_name(&f.method_name) == "ToString")
    {
        return;
    }
    builder.line(&format!(
        "/// <summary>String repr routed through {}.</summary>",
        dbg_sym
    ));
    builder.line("public override string ToString()");
    builder.line("{");
    builder.indent();
    builder.line("if (_disposed) return base.ToString() ?? \"\";");
    // Marshal _inner to AllocHGlobal'd pointer (same pattern as Equals).
    builder.line(&format!(
        "var sz = global::System.Runtime.InteropServices.Marshal.SizeOf<Az{}>();",
        type_name
    ));
    builder.line("var p = global::System.Runtime.InteropServices.Marshal.AllocHGlobal(sz);");
    builder.line("try");
    builder.line("{");
    builder.indent();
    builder.line("global::System.Runtime.InteropServices.Marshal.StructureToPtr(_inner, p, false);");
    builder.line(&format!("var s = NativeMethods.{}(p);", dbg_sym));
    // Decode AzString via marshal to pointer, read vec.ptr/.len, free.
    builder.line(
        "var sPtr = \
         global::System.Runtime.InteropServices.Marshal.AllocHGlobal(global::System.Runtime.InteropServices.\
         Marshal.SizeOf<AzString>());",
    );
    builder.line("try");
    builder.line("{");
    builder.indent();
    builder.line("global::System.Runtime.InteropServices.Marshal.StructureToPtr(s, sPtr, false);");
    builder.line("var vecPtr = global::System.Runtime.InteropServices.Marshal.ReadIntPtr(sPtr, 0);");
    builder.line(
        "var vecLen = (int)global::System.Runtime.InteropServices.Marshal.ReadInt64(sPtr, \
         global::System.IntPtr.Size);",
    );
    builder.line("if (vecPtr == global::System.IntPtr.Zero || vecLen <= 0) return \"\";");
    builder.line("var bytes = new byte[vecLen];");
    builder.line("global::System.Runtime.InteropServices.Marshal.Copy(vecPtr, bytes, 0, vecLen);");
    builder.line("var result = global::System.Text.Encoding.UTF8.GetString(bytes);");
    builder.line("NativeMethods.AzString_delete(sPtr);");
    builder.line("return result;");
    builder.dedent();
    builder.line("}");
    builder.line("finally { global::System.Runtime.InteropServices.Marshal.FreeHGlobal(sPtr); }");
    builder.dedent();
    builder.line("}");
    builder.line("finally { global::System.Runtime.InteropServices.Marshal.FreeHGlobal(p); }");
    builder.dedent();
    builder.line("}");
    builder.blank();
}

/// `IComparable<T>` through the type's ordering export. The wrapper holds
/// a value whose order Rust defines; re-deriving it from the C# fields
/// would be a different order.
fn emit_cs_comparable_if_supported(
    builder: &mut CodeBuilder,
    type_name: &str,
    class_name: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    let Some(func) = derives::ordering_fn(ir, config, type_name) else {
        return;
    };
    builder.line(&format!(
        "/// <summary>Ordering routed through {}.</summary>",
        func.c_name
    ));
    builder.line(&format!("public int CompareTo({} other)", class_name));
    builder.line("{");
    builder.indent();
    // `CompareTo(null)` is "greater than nothing", the convention every
    // System.Collections comparer relies on.
    builder.line("if (other is null) return 1;");
    builder.line("if (_disposed || other._disposed) throw new ObjectDisposedException(nameof(_inner));");
    builder.line(&format!(
        "return __AzDerive.Cmp(_inner, other._inner, NativeMethods.{});",
        managed_c_symbol(func)
    ));
    builder.dedent();
    builder.line("}");
    builder.blank();
}

/// IEnumerable<T> GetEnumerator() body for a Vec wrapper.
///
/// Each yielded element is deep-cloned via the element type's
/// `_clone` C export so the wrapper owns its own heap allocations
/// and survives the Vec being disposed. If `_clone` isn't
/// available, fall back to a buffer-borrowed wrapper marked
/// consumed (its `Dispose()` is a no-op so no AzX_delete on
/// Vec-internal memory).
/// Primitive-element Vec sibling: bulk-copy via `Marshal.Copy` into
/// a C# native typed array (`byte[]`/`int[]`/`long[]`/...). One
/// memcpy — fully independent of the Vec's lifetime.
fn emit_cs_vec_primitive_array(builder: &mut CodeBuilder, _s: &StructDef, elem_rust: &str) {
    let (cs_ty, copy_arr_ty, method_name) = match elem_rust.trim() {
        "u8" | "i8" | "bool" => ("byte", "byte", "ToByteArray"),
        "u16" | "i16" => ("short", "short", "ToShortArray"),
        "u32" | "i32" => ("int", "int", "ToIntArray"),
        "u64" | "i64" | "usize" | "isize" => ("long", "long", "ToLongArray"),
        "f32" => ("float", "float", "ToFloatArray"),
        "f64" => ("double", "double", "ToDoubleArray"),
        _ => return,
    };
    builder.line(&format!(
        "/// <summary>Bulk-copy the Vec's `{}` elements into a {}[] (one Marshal.Copy, \
         GC-owned).</summary>",
        elem_rust, cs_ty
    ));
    builder.line(&format!("public {}[] {}()", cs_ty, method_name));
    builder.line("{");
    builder.indent();
    builder.line(&format!(
        "if (_disposed) return global::System.Array.Empty<{}>();",
        cs_ty
    ));
    builder.line("var __buf = _inner.ptr;");
    builder.line("var __n = (long)_inner.len;");
    builder.line(&format!(
        "if (__buf == global::System.IntPtr.Zero || __n <= 0) return global::System.Array.Empty<{}>();",
        cs_ty
    ));
    builder.line(&format!("var __out = new {}[(int)__n];", cs_ty));
    builder.line("global::System.Runtime.InteropServices.Marshal.Copy(__buf, __out, 0, (int)__n);");
    builder.line("return __out;");
    builder.dedent();
    builder.line("}");
    builder.blank();
    let _ = copy_arr_ty;
}

/// The C-ABI symbol of the `copy_from_ptr` export of Vec class `class`, if it has one.
fn vec_copy_from_ptr_symbol(class: &str, ir: &CodegenIR) -> Option<String> {
    ir.functions
        .iter()
        .find(|f| {
            f.class_name == class
                && f.method_name
                    .chars()
                    .filter(|c| *c != '_')
                    .collect::<String>()
                    .eq_ignore_ascii_case("copyfromptr")
        })
        .map(managed_c_symbol)
}

/// `FromList(params T[] items)`: a Vec built from native items. The items are copied into one
/// native buffer and `copyFromPtr` clones them, so the caller keeps its own items.
///
/// Items are `string`s, the C# number of a primitive, a wrapper class, or the native value of a
/// tagged union. Any other element has no list constructor.
fn emit_cs_vec_from_list(
    builder: &mut CodeBuilder,
    s: &StructDef,
    elem: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    let Some(copy) = vec_copy_from_ptr_symbol(&s.name, ir) else {
        return;
    };
    let class = sanitize_class_name(&s.name);
    let ffi_elem = format!("Az{}", elem);
    let is_string = ir
        .find_struct(elem)
        .is_some_and(|e| matches!(e.category, TypeCategory::String));
    let marshal = "global::System.Runtime.InteropServices.Marshal";
    let prim = match elem.trim() {
        "u8" | "i8" | "bool" => Some("byte"),
        "u16" | "i16" => Some("short"),
        "u32" | "i32" => Some("int"),
        "u64" | "i64" | "usize" | "isize" => Some("long"),
        "f32" => Some("float"),
        "f64" => Some("double"),
        _ => None,
    };
    // The item type of a list of classes (an owning class, or a plain struct whose class only
    // hosts its builders: both have `Raw`) or of native values (a tagged union is no class), and
    // how an item reaches its native value.
    let is_union_list = ir.find_enum(elem).is_some()
        && vec_list_or_union(s, ir).is_some_and(|list| matches!(list.items, VecItems::Wrapper(_)));
    let listed_items: Option<(String, &str)> = if ir
        .find_struct(elem)
        .is_some_and(|e| should_emit_wrapper(e, ir, config))
    {
        Some((sanitize_class_name(elem), ".Raw"))
    } else if is_union_list {
        Some((ffi_elem.clone(), ""))
    } else {
        None
    };
    if let Some(cs) = prim {
        builder.line(&format!(
            "/// <summary>A `{}` of the items (one copy into native memory, then `copyFromPtr`).</summary>",
            s.name
        ));
        builder.line(&format!("public static {} FromList(params {}[] items)", class, cs));
        builder.line("{");
        builder.indent();
        builder.line("var __n = items.Length;");
        builder.line(&format!(
            "var __buf = {marshal}.AllocHGlobal(global::System.Math.Max(1, __n * {marshal}.SizeOf<{cs}>()));"
        ));
        builder.line("try");
        builder.line("{");
        builder.indent();
        builder.line(&format!("{marshal}.Copy(items, 0, __buf, __n);"));
        builder.line(&format!("var __raw = NativeMethods.{copy}(__buf, (UIntPtr)__n);"));
        builder.line(&format!("return new {class}(__raw);"));
        builder.dedent();
        builder.line("}");
        builder.line(&format!("finally {{ {marshal}.FreeHGlobal(__buf); }}"));
        builder.dedent();
        builder.line("}");
        builder.blank();
    } else if is_string {
        builder.line(&format!(
            "/// <summary>A `{}` of the strings (they are copied into native memory, then `copyFromPtr` clones them).</summary>",
            s.name
        ));
        builder.line(&format!("public static {} FromList(params string[] items)", class));
        builder.line("{");
        builder.indent();
        builder.line("var __n = items.Length;");
        builder.line(&format!("var __sz = {marshal}.SizeOf<AzString>();"));
        builder.line(&format!(
            "var __buf = {marshal}.AllocHGlobal(global::System.Math.Max(1, __n * __sz));"
        ));
        builder.line("var __made = new AzString[__n];");
        builder.line("var __done = 0;");
        builder.line("try");
        builder.line("{");
        builder.indent();
        builder.line("for (; __done < __n; __done++)");
        builder.line("{");
        builder.indent();
        builder.line("var __bytes = global::System.Text.Encoding.UTF8.GetBytes(items[__done]);");
        builder.line(&format!(
            "var __p = {marshal}.AllocHGlobal(global::System.Math.Max(1, __bytes.Length));"
        ));
        builder.line(&format!("{marshal}.Copy(__bytes, 0, __p, __bytes.Length);"));
        builder.line("__made[__done] = NativeMethods.AzString_fromUtf8(__p, (UIntPtr)__bytes.Length);");
        builder.line(&format!("{marshal}.FreeHGlobal(__p);"));
        builder.line(&format!(
            "{marshal}.StructureToPtr(__made[__done], global::System.IntPtr.Add(__buf, __done * __sz), false);"
        ));
        builder.dedent();
        builder.line("}");
        builder.line(&format!("var __raw = NativeMethods.{copy}(__buf, (UIntPtr)__n);"));
        builder.line(&format!("return new {class}(__raw);"));
        builder.dedent();
        builder.line("}");
        builder.line("finally");
        builder.line("{");
        builder.indent();
        builder.line(
            "for (var __i = 0; __i < __done; __i++) __AzDerive.Consume(__made[__i], NativeMethods.AzString_delete);",
        );
        builder.line(&format!("{marshal}.FreeHGlobal(__buf);"));
        builder.dedent();
        builder.line("}");
        builder.dedent();
        builder.line("}");
        builder.blank();
    } else if let Some((item, raw)) = listed_items {
        builder.line(&format!(
            "/// <summary>A `{}` of clones of the items (the caller keeps its own).</summary>",
            s.name
        ));
        builder.line(&format!("public static {} FromList(params {}[] items)", class, item));
        builder.line("{");
        builder.indent();
        builder.line("var __n = items.Length;");
        builder.line(&format!("var __sz = {marshal}.SizeOf<{ffi_elem}>();"));
        builder.line(&format!(
            "var __buf = {marshal}.AllocHGlobal(global::System.Math.Max(1, __n * __sz));"
        ));
        builder.line("try");
        builder.line("{");
        builder.indent();
        builder.line("for (var __i = 0; __i < __n; __i++)");
        builder.indent();
        builder.line(&format!(
            "{marshal}.StructureToPtr(items[__i]{raw}, global::System.IntPtr.Add(__buf, __i * __sz), false);"
        ));
        builder.dedent();
        builder.line(&format!("var __raw = NativeMethods.{copy}(__buf, (UIntPtr)__n);"));
        builder.line(&format!("return new {class}(__raw);"));
        builder.dedent();
        builder.line("}");
        builder.line(&format!("finally {{ {marshal}.FreeHGlobal(__buf); }}"));
        builder.dedent();
        builder.line("}");
        builder.blank();
    }
}

fn emit_cs_vec_enumerator(
    builder: &mut CodeBuilder,
    _s: &StructDef,
    elem_type: &str,
    ir: &CodegenIR,
) {
    let elem_ffi = format!("Az{}", elem_type);
    let elem_wrapper = sanitize_class_name(elem_type);
    let clone_call = format_clone_call_cs(elem_type, ir);

    builder.line(&format!(
        "/// <summary>Iterate the Vec yielding {} elements.</summary>",
        elem_wrapper
    ));
    if clone_call.is_some() {
        builder.line(
            "/// <remarks>Each element is deep-cloned via _clone; safe past Vec dispose.</remarks>",
        );
    } else {
        builder.line(
            "/// <remarks>Buffer-borrowed iteration (no _clone available); don't keep yielded \
             wrappers past the Vec's lifetime.</remarks>",
        );
    }
    builder.line(&format!(
        "public global::System.Collections.Generic.IEnumerator<{}> GetEnumerator()",
        elem_wrapper
    ));
    builder.line("{");
    builder.indent();
    builder.line("if (_disposed) yield break;");
    builder.line("var __buf = _inner.ptr;");
    builder.line("var __n = (long)_inner.len;");
    builder.line(&format!(
        "var __sz = global::System.Runtime.InteropServices.Marshal.SizeOf<{}>();",
        elem_ffi
    ));
    builder.line("for (long __i = 0; __i < __n; __i++)");
    builder.line("{");
    builder.indent();
    builder.line("var __ep = global::System.IntPtr.Add(__buf, (int)(__i * __sz));");
    if let Some(ref clone) = clone_call {
        builder.line(&format!("var __cloned = {}(__ep);", clone));
        builder.line(&format!("yield return new {}(__cloned);", elem_wrapper));
    } else {
        builder.line(&format!(
            "var __ev = global::System.Runtime.InteropServices.Marshal.PtrToStructure<{}>(__ep);",
            elem_ffi
        ));
        builder.line(&format!(
            "yield return {}.__Borrow(__ev);",
            elem_wrapper
        ));
    }
    builder.dedent();
    builder.line("}");
    builder.dedent();
    builder.line("}");
    builder.line(
        "global::System.Collections.IEnumerator global::System.Collections.IEnumerable.GetEnumerator() => \
         GetEnumerator();",
    );
    builder.blank();
}

/// Lifetime members of a wrapper class.
///
/// * Owning types (`Az<X>_delete` exists): `Dispose()`, `Dispose(bool)`
///   with the finalizer-thread guard, `~X()`, plus a `_borrowed` flag
///   that turns both into no-ops for engine-owned bytes.
/// * Methods-only types: nothing to free, so no `IDisposable`, no
///   finalizer (a finalizer on a POD value type would be pure overhead
///   and would have to call a `_delete` that does not exist).
/// * Every type: `__Consume()` (ownership moved to the C ABI by value)
///   and `__Borrow(raw)` (wrap engine-owned bytes for the duration of a
///   callback: methods work, nothing is ever freed).
fn emit_dispose_methods(
    builder: &mut CodeBuilder,
    class_name: &str,
    raw_type_name: &str,
    ir: &CodegenIR,
) {
    let has_delete = has_delete_function(raw_type_name, ir);
    if has_delete {
        builder.line("/// <summary>Frees the underlying native resources.</summary>");
        builder.line("public void Dispose()");
        builder.line("{");
        builder.indent();
        builder.line("Dispose(true);");
        builder.line("global::System.GC.SuppressFinalize(this);");
        builder.dedent();
        builder.line("}");
        builder.blank();

        builder.line("private void Dispose(bool disposing)");
        builder.line("{");
        builder.indent();
        builder.line("if (_disposed) return;");
        builder.line("// Borrowed from the engine (callback argument): never free.");
        builder.line("if (_borrowed) { _disposed = true; return; }");
        builder.line("// Finalizer-thread affinity guard: `disposing == false` means we're");
        builder.line("// on the GC finalizer thread. While App.Run is pumping the native");
        builder.line("// event loop on the main thread, Az*_delete from another thread has");
        builder.line("// no teardown guarantee — downgrade the potential cross-thread crash");
        builder.line("// to a leak-with-warning. Dispose() explicitly (or keep the object");
        builder.line("// referenced) to avoid the leak. Deterministic deferred deletion");
        builder.line("// needs a dll-side delete queue drained by the event loop (follow-up).");
        builder.line("if (!disposing && __AzAppLoopState.Running)");
        builder.line("{");
        builder.indent();
        builder.line("_disposed = true;");
        builder.line(&format!(
            "global::System.Console.Error.WriteLine(\"[azul] warning: {} finalized on the GC thread while \
             the App event loop is running; skipping the native delete (memory leaked). Call \
             Dispose() before App.Run or keep the object alive.\");",
            class_name
        ));
        builder.line("return;");
        builder.dedent();
        builder.line("}");
        builder.line("// `disposing` is false when called from the finalizer; native");
        builder.line("// cleanup is still safe because the FFI struct is value-typed.");
        // Use Marshal.AllocHGlobal/StructureToPtr instead of `fixed` so the
        // emit is compatible with PowerShell's Add-Type (PS 7's Roslyn
        // wrapper has no /unsafe option). Slight overhead — one extra alloc
        // — but the call is at Dispose time only.
        builder.line(&format!(
            "var __p = global::System.Runtime.InteropServices.Marshal.AllocHGlobal(global::System.Runtime.\
             InteropServices.Marshal.SizeOf<{}>());",
            ffi_type_name(raw_type_name)
        ));
        builder.line("global::System.Runtime.InteropServices.Marshal.StructureToPtr(_inner, __p, false);");
        builder.line(&format!("NativeMethods.Az{}_delete(__p);", raw_type_name));
        builder.line("global::System.Runtime.InteropServices.Marshal.FreeHGlobal(__p);");
        builder.line("_disposed = true;");
        builder.dedent();
        builder.line("}");
        builder.blank();

        builder.line(&format!("~{}() {{ Dispose(false); }}", class_name));
        builder.blank();
    }

    // Mark this wrapper as consumed without calling Az<X>_delete.
    // Used by codegen-emitted call sites where the C ABI takes
    // ownership of the underlying bytes by-value (DeepCopy `with_*`
    // methods, owned-by-value wrapper args, typed-delegate return
    // splice). Sets `_disposed = true` and suppresses the finalizer
    // so the deferred ~ClassName() doesn't double-drop.
    builder.line(
        "/// <summary>Internal: mark consumed (used by codegen-emitted bridges that transfer \
         ownership by-value to the C ABI).</summary>",
    );
    builder.line("internal void __Consume()");
    builder.line("{");
    builder.indent();
    builder.line("_disposed = true;");
    builder.line("global::System.GC.SuppressFinalize(this);");
    builder.dedent();
    builder.line("}");
    builder.blank();

    // Borrow: wrap bytes the engine still owns (callback arguments,
    // Vec elements without `_clone`). Unlike __Consume the methods stay
    // usable; unlike the plain constructor nothing is ever freed.
    builder.line(
        "/// <summary>Internal: wrap engine-owned bytes without taking ownership (callback \
         arguments). Methods work; Dispose() and the finalizer never free them.</summary>",
    );
    builder.line(&format!(
        "internal static {} __Borrow({} inner)",
        class_name,
        ffi_type_name(raw_type_name)
    ));
    builder.line("{");
    builder.indent();
    builder.line(&format!("var __w = new {}(inner);", class_name));
    if has_delete {
        builder.line("__w._borrowed = true;");
        builder.line("global::System.GC.SuppressFinalize(__w);");
    }
    builder.line("return __w;");
    builder.dedent();
    builder.line("}");
    builder.blank();

    if !has_delete {
        return;
    }
    let ffi = ffi_type_name(raw_type_name);

    // View: an object whose bytes are a field of another object (the
    // getter of a heap-owning field property). Reads and writes go to the
    // parent; like a borrow it never frees anything.
    builder.line(
        "/// <summary>Internal: a view of bytes another object owns (a field of a parent \
         wrapper). Reads and writes reach the parent; Dispose() never frees them.</summary>",
    );
    builder.line(&format!(
        "internal static {} __View(__AzRef<{}> slot)",
        class_name, ffi
    ));
    builder.line("{");
    builder.indent();
    builder.line(&format!("var __w = new {}(default({}));", class_name, ffi));
    builder.line("__w.__view = slot;");
    builder.line("__w._borrowed = true;");
    builder.line("global::System.GC.SuppressFinalize(__w);");
    builder.line("return __w;");
    builder.dedent();
    builder.line("}");
    builder.blank();

    // Take: the value to MOVE into a field. An owned wrapper is consumed
    // (its finalizer disarmed); a borrowed one (a view, a callback
    // argument) still belongs to someone else and is deep-copied instead.
    builder.line(
        "/// <summary>Internal: the value to move into a field setter. An owned object is \
         consumed; a borrowed one (a view, a callback argument) is deep-copied.</summary>",
    );
    builder.line(&format!("internal {} __Take()", ffi));
    builder.line("{");
    builder.indent();
    builder.line(
        "if (_disposed) throw new ObjectDisposedException(nameof(_inner), \"wrapper already \
         disposed or consumed; its native data is no longer owned by this object\");",
    );
    match format_clone_call_cs(raw_type_name, ir) {
        Some(clone) => builder.line(&format!(
            "if (_borrowed) return __AzDerive.Call<{ffi}, {ffi}>(_inner, {clone});"
        )),
        None => builder.line(&format!(
            "if (_borrowed) throw new global::System.InvalidOperationException(\"{} has no \
             deep copy: a borrowed value cannot be moved into a field\");",
            class_name
        )),
    }
    builder.line("var __v = _inner;");
    builder.line("__Consume();");
    builder.line("return __v;");
    builder.dedent();
    builder.line("}");
    builder.blank();
}

// ============================================================================
// Field properties
// ============================================================================

/// The runtime the field properties share: the ref-returning delegate a
/// view reaches its parent's field through, and the string conversions.
fn emit_field_runtime(builder: &mut CodeBuilder, ir: &CodegenIR) {
    builder.line(
        "/// <summary>Internal: a reference to a field inside another object (what a field \
         view reads and writes through).</summary>",
    );
    builder.line("internal delegate ref T __AzRef<T>();");
    builder.blank();

    let Some(string_ty) = ir
        .structs
        .iter()
        .find(|s| matches!(s.category, TypeCategory::String))
        .map(|s| ffi_type_name(&s.name))
    else {
        return;
    };
    let m = "global::System.Runtime.InteropServices.Marshal";
    builder.line(
        "/// <summary>Internal: native string conversions for the string-typed field \
         properties.</summary>",
    );
    builder.line("internal static class __AzField");
    builder.line("{");
    builder.indent();
    builder.line(&format!(
        "/// <summary>Decode the UTF-8 bytes of a {} without consuming it.</summary>",
        string_ty
    ));
    builder.line(&format!("internal static string ReadString({} s)", string_ty));
    builder.line("{");
    builder.indent();
    builder.line("var ptr = s.vec.ptr;");
    builder.line("var len = (long)s.vec.len.ToUInt64();");
    builder.line("if (ptr == global::System.IntPtr.Zero || len <= 0) return \"\";");
    builder.line("var bytes = new byte[len];");
    builder.line(&format!("{m}.Copy(ptr, bytes, 0, (int)len);"));
    builder.line("return global::System.Text.Encoding.UTF8.GetString(bytes);");
    builder.dedent();
    builder.line("}");
    builder.blank();
    builder.line(&format!(
        "/// <summary>A fresh {} holding a copy of `v` (owned by the caller).</summary>",
        string_ty
    ));
    builder.line(&format!("internal static {} MakeString(string v)", string_ty));
    builder.line("{");
    builder.indent();
    builder.line("var bytes = global::System.Text.Encoding.UTF8.GetBytes(v ?? \"\");");
    builder.line(&format!(
        "var buf = {m}.AllocHGlobal(global::System.Math.Max(bytes.Length, 1));"
    ));
    builder.line("try");
    builder.line("{");
    builder.indent();
    builder.line(&format!("{m}.Copy(bytes, 0, buf, bytes.Length);"));
    builder.line(&format!(
        "return NativeMethods.{}_fromUtf8(buf, (UIntPtr)bytes.Length);",
        string_ty
    ));
    builder.dedent();
    builder.line("}");
    builder.line(&format!("finally {{ {m}.FreeHGlobal(buf); }}"));
    builder.dedent();
    builder.line("}");
    builder.dedent();
    builder.line("}");
    builder.blank();
}

/// How one field of a wrapped struct is read and written.
enum CsFieldShape {
    /// A C primitive: read and written in place.
    Prim { ty: String },
    /// The string type: read as a C# `string` (the field is only read),
    /// written as a fresh native string after the old one is released.
    Str { delete: String },
    /// A heap-owning class: read as a live view of the field, written by
    /// moving the argument in (`__Take`) after the old value is released.
    Wrapper { class: String, delete: String },
    /// Any other value type, as its raw `Az*` struct (or C enum). With a
    /// `_delete` the getter deep-copies (no `_clone`: no getter) and the
    /// setter releases the old value first.
    Value {
        ty: String,
        delete: Option<String>,
        clone: Option<String>,
    },
    /// An Option, read and written as its C# nullable (`options`). With a
    /// `_delete` the getter converts a deep copy (no `_clone`: no getter)
    /// and the setter releases the old value first.
    Opt {
        opt: super::options::CsOption,
        delete: Option<String>,
        clone: Option<String>,
    },
}

/// Does `t` carry a callback, a callback wrapper or the type-erased
/// handle (directly, or in a variant of a union / option)? Such fields are
/// wired up by the callback plumbing, never assigned as plain values.
pub(crate) fn field_type_carries_callback(t: &str, ir: &CodegenIR) -> bool {
    use super::super::{managed_host_invoker::is_callback_wrapper, managed_lang_helpers::is_refany_type};
    let direct = |t: &str| {
        let t = t.trim();
        is_callback_wrapper(ir, t)
            || is_refany_type(t, ir)
            || ir.callback_typedefs.iter().any(|c| c.name.trim() == t)
    };
    let t = t.trim();
    if direct(t) {
        return true;
    }
    if let Some(e) = ir.find_enum(t) {
        return e.variants.iter().any(|v| match &v.kind {
            EnumVariantKind::Unit => false,
            EnumVariantKind::Tuple(types) => types.iter().any(|(ty, _)| direct(ty.as_str())),
            EnumVariantKind::Struct(fields) => fields.iter().any(|f| direct(f.type_name.as_str())),
        });
    }
    if let Some(ta) = ir.find_type_alias(t) {
        if let Some(MonomorphizedKind::TaggedUnion { variants, .. }) =
            ta.monomorphized_def.as_ref().map(|m| &m.kind)
        {
            return variants
                .iter()
                .any(|v| v.payload_type.as_deref().is_some_and(|p| direct(p)));
        }
    }
    false
}

/// A C scalar the struct mirror stores as a C# primitive.
fn is_cs_scalar(t: &str) -> bool {
    matches!(
        t,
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
            | "c_char"
            | "c_uchar"
            | "c_int"
            | "c_uint"
            | "char"
    )
}

fn cs_field_shape(
    f: &super::super::ir::FieldDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Option<CsFieldShape> {
    if !f.is_public || f.ref_kind != FieldRefKind::Owned {
        return None;
    }
    let t = f.type_name.trim();
    if t.is_empty() || t.contains(['<', '[', '*', '&']) || matches!(t, "c_void" | "void" | "()") {
        return None;
    }
    if is_cs_scalar(t) {
        return Some(CsFieldShape::Prim {
            ty: ref_kind_field_type(t, &FieldRefKind::Owned, ir),
        });
    }
    if !config.should_include_type(t) || field_type_carries_callback(t, ir) {
        return None;
    }
    let delete = has_delete_function(t, ir).then(|| format!("NativeMethods.{}_delete", ffi_type_name(t)));
    if let Some(opt) = cs_option(t, ir) {
        return Some(CsFieldShape::Opt {
            opt,
            delete,
            clone: format_clone_call_cs(t, ir),
        });
    }
    if ir
        .find_struct(t)
        .is_some_and(|s| matches!(s.category, TypeCategory::String))
    {
        return delete.map(|delete| CsFieldShape::Str { delete });
    }
    if let Some(delete) = delete.clone() {
        if is_owning_wrapper(t, ir)
            && ir.find_struct(t).is_some_and(|s| should_emit_wrapper(s, ir, config))
        {
            return Some(CsFieldShape::Wrapper {
                class: sanitize_class_name(t),
                delete,
            });
        }
    }
    let ty = ref_kind_field_type(t, &FieldRefKind::Owned, ir);
    if ty == "IntPtr" {
        // A recursive or unknown type the mirror only holds as a pointer.
        return None;
    }
    Some(CsFieldShape::Value {
        ty,
        delete,
        clone: format_clone_call_cs(t, ir),
    })
}

/// Every member name the wrapper class of `s` declares besides its field
/// properties: a field property never shadows one (the method wins).
fn class_member_names(s: &StructDef, class_name: &str, ir: &CodegenIR) -> BTreeSet<String> {
    let mut taken: BTreeSet<String> = [
        "Raw",
        "Dispose",
        "Clone",
        "Equals",
        "GetHashCode",
        "ToString",
        "CompareTo",
        "GetEnumerator",
        "GetType",
        "MemberwiseClone",
        "Finalize",
        "ReferenceEquals",
        "Create",
        "__Consume",
        "__Borrow",
        "__View",
        "__Take",
    ]
    .iter()
    .map(|n| n.to_string())
    .collect();
    taken.insert(class_name.to_string());
    for func in ir.functions_for_class(&s.name) {
        taken.insert(idiomatic_method_name(&func.method_name));
        if let Some((smart, _)) = smart_callback_setter_info(func) {
            taken.insert(super::snake_to_pascal(&smart));
        }
    }
    taken
}

/// `Set<Field><T>(HostInvoker.<Kind>WithData<T> fn)` for a field that holds a callback (or an
/// Option of one, where null is None): the delegate is registered as the callback, `T` is the model
/// type the callback receives, and the old value is released.
fn emit_callback_field_setter(
    builder: &mut CodeBuilder,
    f: &super::super::ir::FieldDef,
    cb: &super::super::managed_host_invoker::CallbackFieldInfo,
    taken: &mut BTreeSet<String>,
    guard: &str,
    ir: &CodegenIR,
) {
    let Some(typed) = typed_delegate_info_for_kind(&cb.wrapper, ir) else {
        return;
    };
    let set_name = format!("Set{}", snake_to_pascal(&f.name));
    let fid = format!("_inner.{}", sanitize_identifier(&f.name));
    let held = cb.option.as_deref().unwrap_or(&cb.wrapper);
    let register = format!("HostInvoker.Register{}<T>(fn)", cb.wrapper);
    let (nullable, build) = match &cb.option {
        Some(option) => {
            let (Some(none), Some(some)) = (
                ir.variant_constructor(option, "None"),
                ir.variant_constructor(option, "Some"),
            ) else {
                return;
            };
            (
                "?",
                format!(
                    "var __nv = fn is null ? NativeMethods.{}() : NativeMethods.{}({});",
                    managed_c_symbol(none),
                    managed_c_symbol(some),
                    register
                ),
            )
        }
        None => ("", format!("var __nv = {};", register)),
    };
    if !taken.insert(set_name.clone()) {
        return;
    }
    builder.line(&format!(
        "/// <summary>Sets the `{}` field to `fn`, registered as the {}: `T` is the model type the \
         callback receives. The old value is released{}.</summary>",
        f.name,
        cb.wrapper,
        if cb.option.is_some() { "; null is None" } else { "" }
    ));
    builder.line(&format!(
        "public void {}<T>(HostInvoker.{}{} fn) where T : class",
        set_name,
        typed.delegate_name(),
        nullable
    ));
    builder.line("{");
    builder.indent();
    builder.line(guard);
    builder.line(&build);
    if has_delete_function(held, ir) {
        builder.line(&format!(
            "__AzDerive.Consume({}, NativeMethods.{}_delete);",
            fid,
            ffi_type_name(held)
        ));
    }
    builder.line(&format!("{} = __nv;", fid));
    builder.dedent();
    builder.line("}");
    builder.blank();
}

/// `<Class>.Create(field, ...)` for a struct that owns heap memory and is only its fields
/// (`ListViewRow.Create(cells, height)`): the value is built from the field values in declaration
/// order, which is the only way to make one, since the wrapper's constructor is internal.
///
/// A parameter has the type the field's property takes: a number or a raw value as it is, a text
/// as a C# `string`, a class (consumed: its value moves into the new one) and an Option as its
/// nullable (null is None). A struct that has a `create` of its own keeps that one (see
/// [`owning_record_fields`]).
fn emit_cs_record_create(
    builder: &mut CodeBuilder,
    s: &StructDef,
    class_name: &str,
    ffi_name: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    let Some(fields) = owning_record_fields(s, ir, config) else {
        return;
    };
    if ir
        .functions_for_class(&s.name)
        .any(|f| idiomatic_method_name(&f.method_name) == "Create")
    {
        return;
    }
    let mut params: Vec<String> = Vec::new();
    let mut moves: Vec<String> = Vec::new();
    for (f, _) in &fields {
        let Some(shape) = cs_field_shape(f, ir, config) else {
            return;
        };
        let field = sanitize_identifier(&f.name);
        let (ty, value) = match &shape {
            CsFieldShape::Prim { ty } | CsFieldShape::Value { ty, .. } => {
                (ty.clone(), field.clone())
            }
            CsFieldShape::Str { .. } => {
                ("string".to_string(), format!("__AzField.MakeString({field})"))
            }
            CsFieldShape::Wrapper { class, .. } => (class.clone(), format!("{field}.__Take()")),
            CsFieldShape::Opt { opt, .. } => (opt.native(), opt.into_raw(&field)),
        };
        params.push(format!("{ty} {field}"));
        moves.push(format!("__v.{field} = {value};"));
    }
    builder.line(
        "/// <summary>Builds the value from its field values, in declaration order: a class \
         is moved in (consumed), a string is copied and null is None.</summary>",
    );
    builder.line(&format!("public static {class_name} Create({})", params.join(", ")));
    builder.line("{");
    builder.indent();
    builder.line(&format!("var __v = new {ffi_name}();"));
    for m in &moves {
        builder.line(m);
    }
    builder.line(&format!("return new {class_name}(__v);"));
    builder.dedent();
    builder.line("}");
    builder.blank();
}

/// Properties for the public fields of a wrapped struct, so a class's
/// fields are as reachable as a struct's:
///
/// - a scalar reads and writes in place; a string reads as a C# `string`
///   (the field is not consumed) and writes a fresh native string after
///   releasing the old one;
/// - a heap-owning class field reads as a live VIEW of the field, so
///   nested writes (`opts.WindowState.Title = "x"`) reach the parent;
///   assigning releases the old value and consumes the new object (a
///   borrowed one is deep-copied);
/// - a value-type field reads as a copy (C# rejects `x.Size.dpi = 2` at
///   compile time, so a nested write is never silently lost: modify the
///   copy and assign it back).
///
/// An api.json method of the same name wins: the property is then emitted
/// as `Get<Field>()` / `Set<Field>(value)` methods where those are free.
fn emit_field_properties(
    builder: &mut CodeBuilder,
    s: &StructDef,
    class_name: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    // A Vec / the string type: their fields are the buffer itself.
    // Callback wrappers and RefAny: plumbing, not data.
    if matches!(
        s.category,
        TypeCategory::Vec | TypeCategory::String | TypeCategory::RefAny
    ) || detect_vec_elem_type_cs(s).is_some()
        || s.callback_wrapper_info.is_some()
    {
        return;
    }
    let mut taken = class_member_names(s, class_name, ir);
    let guard = "if (_disposed) throw new ObjectDisposedException(nameof(_inner));";

    for f in &s.fields {
        // A callback has no value form in C#: its setter takes the typed delegate.
        if f.is_public && f.ref_kind == FieldRefKind::Owned {
            if let Some(cb) = callback_field_info(ir, &f.type_name) {
                emit_callback_field_setter(builder, f, &cb, &mut taken, guard, ir);
                continue;
            }
        }
        let Some(shape) = cs_field_shape(f, ir, config) else {
            continue;
        };
        let mut prop = snake_to_pascal(&f.name);
        if prop.starts_with(|c: char| c.is_ascii_digit()) {
            prop = format!("Item{}", prop);
        }
        let fid = format!("_inner.{}", sanitize_identifier(&f.name));

        // Bodies, one string per line; each leading '>' is one extra
        // indent level.
        let (ty, getter, setter, what): (String, Option<Vec<String>>, Vec<String>, String) =
            match &shape {
                CsFieldShape::Prim { ty } => (
                    ty.clone(),
                    Some(vec![format!("return {fid};")]),
                    vec![format!("{fid} = value;")],
                    format!("The `{}` field.", f.name),
                ),
                CsFieldShape::Str { delete } => (
                    "string".to_string(),
                    Some(vec![format!("return __AzField.ReadString({fid});")]),
                    vec![
                        "var __nv = __AzField.MakeString(value);".to_string(),
                        format!("__AzDerive.Consume({fid}, {delete});"),
                        format!("{fid} = __nv;"),
                    ],
                    format!(
                        "The `{}` field. Reading copies the text out; assigning releases the old \
                         string.",
                        f.name
                    ),
                ),
                CsFieldShape::Wrapper { class, delete } => (
                    class.clone(),
                    Some(vec![
                        // Qualified: inside a class with a `Dom()` method a
                        // bare `Dom` names the method (CS0119).
                        format!("return global::Azul.{class}.__View(() =>"),
                        "{".to_string(),
                        format!(">{guard}"),
                        format!(">return ref {fid};"),
                        "});".to_string(),
                    ]),
                    vec![
                        "var __nv = value.__Take();".to_string(),
                        format!("__AzDerive.Consume({fid}, {delete});"),
                        format!("{fid} = __nv;"),
                    ],
                    format!(
                        "The `{}` field as a live view: writes through it change this object \
                         (valid while this object lives; Clone() it for an independent copy). \
                         Assigning releases the old value and consumes the new one (a borrowed \
                         one is deep-copied).",
                        f.name
                    ),
                ),
                CsFieldShape::Value { ty, delete, clone } => {
                    let getter = match (delete, clone) {
                        (None, _) => Some(vec![format!("return {fid};")]),
                        (Some(_), Some(c)) => {
                            Some(vec![format!("return __AzDerive.Call<{ty}, {ty}>({fid}, {c});")])
                        }
                        // Heap-owning without a deep copy: a shallow copy
                        // would be freed twice.
                        (Some(_), None) => None,
                    };
                    let mut setter = Vec::new();
                    if let Some(d) = delete {
                        setter.push(format!("__AzDerive.Consume({fid}, {d});"));
                    }
                    setter.push(format!("{fid} = value;"));
                    let what = if delete.is_some() {
                        format!(
                            "A deep copy of the `{}` field; assigning releases the old value and \
                             moves the new one in.",
                            f.name
                        )
                    } else {
                        format!(
                            "A copy of the `{}` field (a value type: modify the copy and assign it \
                             back, `var v = x.{prop}; ...; x.{prop} = v;`).",
                            f.name
                        )
                    };
                    (ty.clone(), getter, setter, what)
                }
                CsFieldShape::Opt { opt, delete, clone } => {
                    let ffi = ffi_type_name(f.type_name.trim());
                    let getter = match (delete, clone) {
                        (None, _) => Some(vec![format!("return {};", opt.take(&fid))]),
                        (Some(_), Some(c)) => Some(vec![format!(
                            "return {};",
                            opt.take(&format!("__AzDerive.Call<{ffi}, {ffi}>({fid}, {c})"))
                        )]),
                        (Some(_), None) => None,
                    };
                    let mut setter = vec![format!("var __nv = {};", opt.into_raw("value"))];
                    if let Some(d) = delete {
                        setter.push(format!("__AzDerive.Consume({fid}, {d});"));
                    }
                    setter.push(format!("{fid} = __nv;"));
                    let what = format!(
                        "The `{}` field as a nullable (null is None): reading copies it out, \
                         assigning releases the old value.",
                        f.name
                    );
                    (opt.native(), getter, setter, what)
                }
            };

        let emit_body = |b: &mut CodeBuilder, lines: &[String]| {
            b.line(guard);
            for l in lines {
                let depth = l.chars().take_while(|c| *c == '>').count();
                for _ in 0..depth {
                    b.indent();
                }
                b.line(&l[depth..]);
                for _ in 0..depth {
                    b.dedent();
                }
            }
        };
        let emit_doc = |b: &mut CodeBuilder| {
            b.line(&format!("/// <summary>{}</summary>", xml_escape(&what)));
            if let Some(d) = &f.doc {
                b.line(&format!("/// <remarks>{}</remarks>", xml_escape(d)));
            }
        };

        if !taken.contains(&prop) {
            taken.insert(prop.clone());
            emit_doc(builder);
            builder.line(&format!("public {} {}", ty, prop));
            builder.line("{");
            builder.indent();
            if let Some(g) = &getter {
                builder.line("get");
                builder.line("{");
                builder.indent();
                emit_body(builder, g);
                builder.dedent();
                builder.line("}");
            }
            builder.line("set");
            builder.line("{");
            builder.indent();
            emit_body(builder, &setter);
            builder.dedent();
            builder.line("}");
            builder.dedent();
            builder.line("}");
            builder.blank();
            continue;
        }

        // The name belongs to a method: plain accessor methods instead.
        let get_name = format!("Get{}", prop);
        if let Some(g) = &getter {
            if !taken.contains(&get_name) {
                taken.insert(get_name.clone());
                emit_doc(builder);
                builder.line(&format!("public {} {}()", ty, get_name));
                builder.line("{");
                builder.indent();
                emit_body(builder, g);
                builder.dedent();
                builder.line("}");
                builder.blank();
            }
        }
        let set_name = format!("Set{}", prop);
        if !taken.contains(&set_name) {
            taken.insert(set_name.clone());
            emit_doc(builder);
            builder.line(&format!("public void {}({} value)", set_name, ty));
            builder.line("{");
            builder.indent();
            emit_body(builder, &setter);
            builder.dedent();
            builder.line("}");
            builder.blank();
        }
    }
}

// ============================================================================
// Method emission
// ============================================================================

/// The api.json arguments a wrapper method declares as C# parameters: the
/// implicit self of an instance / clone method is dropped (it is `this`).
///
/// `pub(crate)` so the PowerShell cmdlets, which forward to these methods,
/// declare exactly the same parameters.
pub(crate) fn cs_user_args(func: &FunctionDef) -> Vec<&FunctionArg> {
    // The first parameter of an instance/clone/deepcopy method is the
    // implicit self pointer. `func.args[0]` is the self regardless of
    // its declared name in api.json (which can be the lowercased class,
    // `self`, or — in the trait-impl case — synonyms like `instance`).
    let takes_self = matches!(
        func.kind,
        FunctionKind::Method | FunctionKind::MethodMut | FunctionKind::DeepCopy
    );
    if takes_self {
        func.args.iter().skip(1).collect()
    } else {
        let class_lower = func.class_name.to_lowercase();
        func.args
            .iter()
            .filter(|a| a.name != class_lower && a.name != "self")
            .collect()
    }
}

/// The C# parameter type a wrapper method declares for `a`:
/// 1. an owned string → `string` (converted to a native string inside);
/// 2. an owned arg of an owning wrapper class → that class (consumed by
///    the call);
/// 3. any other owned arg → its FFI type; a reference → `IntPtr`.
///
/// `pub(crate)` for the PowerShell cmdlets (see [`cs_user_args`]).
pub(crate) fn cs_param_type(a: &FunctionArg, ir: &CodegenIR) -> String {
    let owned = matches!(a.ref_kind, ArgRefKind::Owned);
    // "Is this the API's string type?" is a CATEGORY question.
    let is_string = ir
        .find_struct(a.type_name.trim())
        .is_some_and(|s| matches!(s.category, TypeCategory::String));
    if owned && is_string {
        "string".to_string()
    } else if let Some(opt) = owned.then(|| cs_option(&a.type_name, ir)).flatten() {
        // `null` is None; see `options`.
        opt.native()
    } else if owned && is_owning_wrapper(a.type_name.trim(), ir) {
        // C# wrapper class name strips the `Az` prefix.
        a.type_name.trim().to_string()
    } else if owned {
        map_type_to_csharp(&a.type_name, ir)
    } else {
        "IntPtr".to_string()
    }
}

/// A typed overload for every method that takes a `RefAny` data argument
/// followed by a callback wrapper (`FileDialog.OpenDirectory(title,
/// default_path, data, on_result)`): the data is any object `T` and the
/// callback the typed delegate of its kind, both wrapped and registered
/// inside, the same way the smart `On<Event><T>` builders do it. Those
/// builders cover the `with_on_*` setters, so those are skipped here.
fn emit_typed_data_callback_overload(
    builder: &mut CodeBuilder,
    class_name: &str,
    func: &FunctionDef,
    ir: &CodegenIR,
) {
    if func.kind.is_trait_function() || smart_callback_setter_info(func).is_some() {
        return;
    }
    let user_args = cs_user_args(func);
    let is_refany = |a: &FunctionArg| {
        matches!(a.ref_kind, ArgRefKind::Owned)
            && ir
                .find_struct(a.type_name.trim())
                .is_some_and(|s| matches!(s.category, TypeCategory::RefAny))
    };
    let wrapper_of = |a: &FunctionArg| {
        a.callback_info
            .as_ref()
            .filter(|c| matches!(a.ref_kind, ArgRefKind::Owned) && c.callback_wrapper_name == a.type_name.trim())
            .map(|c| c.callback_wrapper_name.clone())
    };
    let Some(data_at) = (0..user_args.len().saturating_sub(1))
        .find(|&i| is_refany(user_args[i]) && wrapper_of(user_args[i + 1]).is_some())
    else {
        return;
    };
    let wrapper = wrapper_of(user_args[data_at + 1]).unwrap_or_default();
    let Some(typed) = typed_delegate_info_for_kind(&wrapper, ir) else {
        return;
    };
    let mut params = Vec::new();
    let mut call = Vec::new();
    for (j, a) in user_args.iter().enumerate() {
        let name = sanitize_identifier(&a.name);
        if j == data_at {
            params.push(format!("T {}", name));
            call.push(format!("new RefAny(HostInvoker.RefanyCreate({}))", name));
        } else if j == data_at + 1 {
            params.push(format!("HostInvoker.{} {}", typed.delegate_name(), name));
            call.push(format!(
                "new {}(HostInvoker.Register{}<T>({}))",
                sanitize_class_name(&wrapper),
                wrapper,
                name
            ));
        } else {
            params.push(format!("{} {}", cs_param_type(a, ir), name));
            call.push(name);
        }
    }
    let is_static = matches!(
        func.kind,
        FunctionKind::Constructor | FunctionKind::StaticMethod | FunctionKind::Default
    );
    let ret = cs_displayed_return(class_name, func, ir);
    let method = idiomatic_method_name(&func.method_name);
    builder.line(&format!(
        "/// <summary>Typed {}: `{}` is handed back to the callback as `T`; RefAny wrapping \
         and callback registration happen inside.</summary>",
        method,
        sanitize_identifier(&user_args[data_at].name)
    ));
    builder.line(&format!(
        "public {}{} {}<T>({}) where T : class",
        if is_static { "static " } else { "" },
        ret,
        method,
        params.join(", ")
    ));
    builder.line("{");
    builder.indent();
    let invoke = format!("{}({})", method, call.join(", "));
    if ret == "void" {
        builder.line(&format!("{};", invoke));
    } else {
        builder.line(&format!("return {};", invoke));
    }
    builder.dedent();
    builder.line("}");
    builder.blank();
}

/// A typed overload for every function that takes the core form of a callback
/// (`ImageRef.Callback(CoreRenderImageCallback, RefAny)`) and a `RefAny`: the
/// callback is the typed delegate of its kind and the data any object `T`.
/// The delegate is registered as the kind's callback, converted to the core
/// struct through the kind's own conversion method, and the data is wrapped,
/// the same way the overloads of `emit_typed_data_callback_overload` do it.
fn emit_core_callback_overload(
    builder: &mut CodeBuilder,
    class_name: &str,
    func: &FunctionDef,
    ir: &CodegenIR,
) {
    if func.kind.is_trait_function() {
        return;
    }
    let user_args = cs_user_args(func);
    let Some(callback_at) = user_args
        .iter()
        .position(|a| core_callback_arg(func, a, ir).is_some())
    else {
        return;
    };
    let Some(info) = core_callback_arg(func, user_args[callback_at], ir) else {
        return;
    };
    let Some(data_at) = user_args.iter().position(|a| {
        matches!(a.ref_kind, ArgRefKind::Owned)
            && ir
                .find_struct(a.type_name.trim())
                .is_some_and(|s| matches!(s.category, TypeCategory::RefAny))
    }) else {
        return;
    };
    let Some(typed) = typed_delegate_info_for_kind(&info.wrapper, ir) else {
        return;
    };
    let Some(to_core) = ir
        .functions_for_class(&info.wrapper)
        .find(|f| f.c_name == info.to_core)
    else {
        return;
    };
    let mut params = Vec::new();
    let mut call = Vec::new();
    for (j, a) in user_args.iter().enumerate() {
        let name = sanitize_identifier(&a.name);
        if j == callback_at {
            params.push(format!("HostInvoker.{} {}", typed.delegate_name(), name));
            call.push(format!(
                "new {}(HostInvoker.Register{}<T>({})).{}()",
                sanitize_class_name(&info.wrapper),
                info.wrapper,
                name,
                idiomatic_method_name(&to_core.method_name)
            ));
        } else if j == data_at {
            params.push(format!("T {}", name));
            call.push(format!("new RefAny(HostInvoker.RefanyCreate({}))", name));
        } else {
            params.push(format!("{} {}", cs_param_type(a, ir), name));
            call.push(name);
        }
    }
    let is_static = matches!(
        func.kind,
        FunctionKind::Constructor | FunctionKind::StaticMethod | FunctionKind::Default
    );
    let ret = cs_displayed_return(class_name, func, ir);
    let method = idiomatic_method_name(&func.method_name);
    builder.line(&format!(
        "/// <summary>Typed {}: `{}` is registered as the {} and `{}` is handed back to it \
         as `T`; the registration and the RefAny wrapping happen inside.</summary>",
        method,
        sanitize_identifier(&user_args[callback_at].name),
        info.wrapper,
        sanitize_identifier(&user_args[data_at].name)
    ));
    builder.line(&format!(
        "public {}{} {}<T>({}) where T : class",
        if is_static { "static " } else { "" },
        ret,
        method,
        params.join(", ")
    ));
    builder.line("{");
    builder.indent();
    let invoke = format!("{}({})", method, call.join(", "));
    if ret == "void" {
        builder.line(&format!("{};", invoke));
    } else {
        builder.line(&format!("return {};", invoke));
    }
    builder.dedent();
    builder.line("}");
    builder.blank();
}

/// The C# number a slice of `item` (`u8`, `f32`, ...) holds, or `None` for a number a pinned
/// array cannot carry.
fn cs_slice_number(item: &str) -> Option<&'static str> {
    Some(match item {
        "u8" => "byte",
        "i8" => "sbyte",
        "u16" => "ushort",
        "i16" => "short",
        "u32" => "uint",
        "i32" => "int",
        "u64" => "ulong",
        "i64" => "long",
        "usize" => "UIntPtr",
        "isize" => "IntPtr",
        "f32" => "float",
        "f64" => "double",
        _ => return None,
    })
}

/// A typed overload for every function that takes a borrowed read-only slice (`U8VecRef`,
/// `TessellatedSvgNodeVecRef`): the slice is a C# array. An array of numbers is pinned for the
/// call; an array of classes is copied (their native values) into one native buffer for the call,
/// and the classes keep their memory. The engine only reads the slice during the call.
fn emit_slice_overload(
    builder: &mut CodeBuilder,
    class_name: &str,
    func: &FunctionDef,
    ir: &CodegenIR,
) {
    if func.kind.is_trait_function() {
        return;
    }
    let user_args = cs_user_args(func);
    if !user_args.iter().any(|a| borrowed_slice_items(a, ir).is_some()) {
        return;
    }
    let marshal = "global::System.Runtime.InteropServices.Marshal";
    let mut params = Vec::new();
    let mut call = Vec::new();
    let mut before = Vec::new();
    let mut after = Vec::new();
    for a in &user_args {
        let name = sanitize_identifier(&a.name);
        let stem = name.trim_start_matches('@').to_string();
        let slice_ty = format!("Az{}", a.type_name.trim());
        match borrowed_slice_items(a, ir) {
            Some(VecItems::Prim(item)) => {
                let Some(number) = cs_slice_number(&item) else {
                    return;
                };
                params.push(format!("{}[] {}", number, name));
                before.push(format!(
                    "var __{stem}_pin = global::System.Runtime.InteropServices.GCHandle.Alloc({name}, \
                     global::System.Runtime.InteropServices.GCHandleType.Pinned);"
                ));
                call.push(format!(
                    "new {slice_ty} {{ ptr = __{stem}_pin.AddrOfPinnedObject(), len = (UIntPtr){name}.Length }}"
                ));
                after.push(format!("__{stem}_pin.Free();"));
            }
            Some(VecItems::Wrapper(item)) => {
                let ffi_item = format!("Az{}", item);
                params.push(format!("{}[] {}", sanitize_class_name(&item), name));
                before.push(format!(
                    "var __{stem}_sz = {marshal}.SizeOf<{ffi_item}>();"
                ));
                before.push(format!(
                    "var __{stem}_buf = {marshal}.AllocHGlobal(global::System.Math.Max(1, {name}.Length * __{stem}_sz));"
                ));
                before.push(format!(
                    "for (var __{stem}_i = 0; __{stem}_i < {name}.Length; __{stem}_i++) \
                     {marshal}.StructureToPtr({name}[__{stem}_i].Raw, \
                     global::System.IntPtr.Add(__{stem}_buf, __{stem}_i * __{stem}_sz), false);"
                ));
                call.push(format!(
                    "new {slice_ty} {{ ptr = __{stem}_buf, len = (UIntPtr){name}.Length }}"
                ));
                after.push(format!("{marshal}.FreeHGlobal(__{stem}_buf);"));
                after.push(format!("global::System.GC.KeepAlive({name});"));
            }
            _ => {
                params.push(format!("{} {}", cs_param_type(a, ir), name));
                call.push(name);
            }
        }
    }
    let is_static = matches!(
        func.kind,
        FunctionKind::Constructor | FunctionKind::StaticMethod | FunctionKind::Default
    );
    let ret = cs_displayed_return(class_name, func, ir);
    let method = idiomatic_method_name(&func.method_name);
    builder.line(&format!(
        "/// <summary>{} with the borrowed slice arguments as C# arrays; the engine reads them \
         during the call only.</summary>",
        method
    ));
    builder.line(&format!(
        "public {}{} {}({})",
        if is_static { "static " } else { "" },
        ret,
        method,
        params.join(", ")
    ));
    builder.line("{");
    builder.indent();
    for l in &before {
        builder.line(l);
    }
    builder.line("try");
    builder.line("{");
    builder.indent();
    let invoke = format!("{}({})", method, call.join(", "));
    if ret == "void" {
        builder.line(&format!("{};", invoke));
    } else {
        builder.line(&format!("return {};", invoke));
    }
    builder.dedent();
    builder.line("}");
    builder.line("finally");
    builder.line("{");
    builder.indent();
    for l in &after {
        builder.line(l);
    }
    builder.dedent();
    builder.line("}");
    builder.dedent();
    builder.line("}");
    builder.blank();
}

/// The return type a wrapper method declares: the class itself, a wrapper
/// class (owning or a value type), an Option's nullable, a Result's Ok type,
/// or the FFI type.
fn cs_displayed_return(class_name: &str, func: &FunctionDef, ir: &CodegenIR) -> String {
    let return_cs = func
        .return_type
        .as_ref()
        .map(|r| map_type_to_csharp(r, ir))
        .unwrap_or_else(|| "void".to_string());
    let returns_self = func
        .return_type
        .as_deref()
        .is_some_and(|r| r.trim() == func.class_name);
    if returns_self {
        return class_name.to_string();
    }
    let idiom = classify_return(func, ir);
    if matches!(idiom, ReturnIdiom::Plain) {
        if let Some(r) = func
            .return_type
            .as_deref()
            .map(str::trim)
            .filter(|r| has_wrapper_class(r, ir))
        {
            return r.to_string();
        }
    }
    match &idiom {
        ReturnIdiom::Plain => return_cs,
        ReturnIdiom::Option {
            payload_ty,
            ref_kind,
        } => {
            let raw = ref_kind_field_type(payload_ty, ref_kind, ir);
            let display = payload_display_cs(&raw, ir);
            // Value-type payloads (primitives + structs) become
            // `Nullable<T>`; wrapper-class payloads (`Dom?`) and `string?`
            // use the same spelling as a nullable-reference annotation.
            format!("{}?", display)
        }
        ReturnIdiom::Result {
            payload_ty,
            ref_kind,
        } => payload_display_cs(&ref_kind_field_type(payload_ty, ref_kind, ir), ir),
    }
}

fn emit_wrapper_method(
    builder: &mut CodeBuilder,
    class_name: &str,
    func: &FunctionDef,
    ir: &CodegenIR,
    event_loop_methods: &BTreeSet<String>,
) {
    let method_name = idiomatic_method_name(&func.method_name);
    let ffi_class_name = ffi_type_name(&func.class_name);

    // Skip auto-generated default constructors with no body — there's
    // nothing meaningful to surface beyond `new T()`.
    let _ = func.is_const;

    let return_cs = func
        .return_type
        .as_ref()
        .map(|r| map_type_to_csharp(r, ir))
        .unwrap_or_else(|| "void".to_string());

    // The first parameter of an instance/clone/deepcopy method is the
    // implicit self pointer. `func.args[0]` is the self regardless of
    // its declared name in api.json (which can be the lowercased class,
    // `self`, or — in the trait-impl case — synonyms like `instance`).
    // Skip args[0] for takes_self methods to avoid double-counting it as
    // a user argument.
    let takes_self = matches!(
        func.kind,
        FunctionKind::Method | FunctionKind::MethodMut | FunctionKind::DeepCopy
    );
    let user_args: Vec<&FunctionArg> = cs_user_args(func);

    // Auto-conversion rules (mirrors Java/Kotlin; pure type-driven, no
    // method-name allowlist):
    // 1. Owned `String` arg → param takes `string`; emit UTF-8 → AzString_fromUtf8 conversion at
    //    the start of the body.
    // 2. Owned wrapper-class arg → param takes the wrapper class (e.g. `Dom child` rather than
    //    `AzDom child`); the call site reaches into `child.Raw` (every emitted wrapper class
    //    exposes `Raw => _inner`).
    // "Is this the API's string type?" is a CATEGORY question — the IR
    // marks exactly one type `TypeCategory::String` — not a name one.
    let is_string_type = |t: &str| {
        ir.find_struct(t.trim())
            .is_some_and(|s| matches!(s.category, TypeCategory::String))
    };
    let is_az_string_owned_arg = |a: &&FunctionArg| -> bool {
        is_string_type(&a.type_name) && matches!(a.ref_kind, ArgRefKind::Owned)
    };
    // Owned arg of an OWNING wrapper type: the C ABI takes the bytes by
    // value, so the wrapper is consumed after the call. (The string type
    // has an owning wrapper too but is handled by rule 1 above.)
    let is_wrapper_class_owned_arg = |a: &&FunctionArg| -> bool {
        matches!(a.ref_kind, ArgRefKind::Owned)
            && !is_string_type(&a.type_name)
            && is_owning_wrapper(a.type_name.trim(), ir)
    };
    // Raw callback-typedef arg (`AzLayoutCallbackType cb`): P/Invoke
    // marshals the delegate to a function pointer but does not root it,
    // and libazul keeps the pointer — pin the delegate for the process
    // lifetime before the call.
    let is_raw_callback_arg = |a: &&FunctionArg| -> bool {
        let tn = a.type_name.trim();
        ir.is_callback_typedef(tn)
    };

    // Build argument signature.
    let arg_sig: Vec<String> = user_args
        .iter()
        .map(|a| format!("{} {}", cs_param_type(a, ir), sanitize_identifier(&a.name)))
        .collect();

    // Determine how the C ABI receives the implicit self:
    // - `Owned` (by-value) → pass `_inner` directly, no Marshal alloc.
    // - `Ref/RefMut/Ptr/PtrMut` → IntPtr to a heap-copy via `__self`.
    let self_by_value = takes_self
        && func
            .args
            .first()
            .map(|a| matches!(a.ref_kind, ArgRefKind::Owned))
            .unwrap_or(false);
    let mut call_args: Vec<String> = Vec::new();
    // Names to mark consumed (no-op their finalizer's Az<X>_delete)
    // after the C-ABI call: any wrapper passed by-value, plus the
    // implicit `this` when self_by_value.
    let mut consume_after_call: Vec<String> = Vec::new();
    if takes_self {
        if self_by_value {
            call_args.push("_inner".to_string());
            // DeepCopy / consuming-self method.
            consume_after_call.push("this".to_string());
        } else {
            call_args.push("(IntPtr)__self".to_string());
        }
    }
    // Callback args: no auto-substitution at the wrapper-method
    // boundary. The wrapper's parameter type matches the C ABI
    // (`AzCallback` struct or `AzCallbackType` typedef) and is passed
    // through unchanged; the typed smart builders/factories emitted in
    // `emit_wrapper_class` are the idiomatic entry points. A raw
    // typedef delegate is pinned (see `is_raw_callback_arg`).
    //
    // Auto-string-conversion: see rule predicate above. Owned `String`
    // args get a UTF-8-bytes → AzString_fromUtf8 conversion emitted at
    // the start of the method body; the call site uses the converted
    // local name instead of the raw parameter.
    let mut pre_call_lines: Vec<String> = Vec::new();
    for a in &user_args {
        let raw_name = sanitize_identifier(&a.name);
        let owned_option = matches!(a.ref_kind, ArgRefKind::Owned)
            .then(|| cs_option(&a.type_name, ir))
            .flatten();
        if is_raw_callback_arg(a) {
            pre_call_lines.push(format!("HostInvoker.__Pin({});", raw_name));
            call_args.push(raw_name);
        } else if let Some(opt) = owned_option {
            let local = format!("__{}_opt", raw_name.trim_start_matches('@'));
            pre_call_lines.push(format!("var {} = {};", local, opt.into_raw(&raw_name)));
            call_args.push(local);
        } else if is_az_string_owned_arg(a) {
            // C# keyword-escapes with `@` prefix; strip it so local var
            // names like `__@class_bytes` (invalid) become
            // `__class_bytes` (valid).
            let stem = raw_name.trim_start_matches('@');
            let az_name = format!("__{}_az", stem);
            let bytes_name = format!("__{}_bytes", stem);
            let ptr_name = format!("__{}_ptr", stem);
            pre_call_lines.push(format!(
                "var {bytes} = global::System.Text.Encoding.UTF8.GetBytes({raw});",
                bytes = bytes_name,
                raw = raw_name,
            ));
            pre_call_lines.push(format!(
                "var {ptr} = global::System.Runtime.InteropServices.Marshal.AllocHGlobal({bytes}.Length);",
                ptr = ptr_name,
                bytes = bytes_name,
            ));
            pre_call_lines.push(format!(
                "global::System.Runtime.InteropServices.Marshal.Copy({bytes}, 0, {ptr}, {bytes}.Length);",
                bytes = bytes_name,
                ptr = ptr_name,
            ));
            pre_call_lines.push(format!(
                "var {az} = NativeMethods.AzString_fromUtf8({ptr}, (UIntPtr){bytes}.Length);",
                az = az_name,
                ptr = ptr_name,
                bytes = bytes_name,
            ));
            // Free the temp buffer once AzString_fromUtf8 has owned the
            // bytes (the AzString takes a copy internally).
            pre_call_lines.push(format!(
                "global::System.Runtime.InteropServices.Marshal.FreeHGlobal({ptr});",
                ptr = ptr_name,
            ));
            call_args.push(az_name);
        } else if is_wrapper_class_owned_arg(a) {
            // The C ABI takes the value and frees it. `__Take()` moves an
            // owned wrapper in (and disarms its finalizer); a borrowed one
            // - a callback argument the engine frees after the callback,
            // like a resume callback's `result` handed to `Downcast` - is
            // deep-copied first, so it is never freed twice.
            call_args.push(format!("{}.__Take()", raw_name));
        } else {
            call_args.push(raw_name);
        }
    }

    let is_static = matches!(
        func.kind,
        FunctionKind::Constructor | FunctionKind::StaticMethod | FunctionKind::Default
    );

    // Emit doc comment.
    if !func.doc.is_empty() {
        for d in &func.doc {
            builder.line(&format!("/// <summary>{}</summary>", xml_escape(d)));
        }
    }

    // Constructors and static factories return a wrapper around the
    // returned FFI struct; instance methods simply delegate.
    //
    // Methods inherited from `System.Object` (ToString, GetHashCode,
    // Equals, GetType) need `new` (or `override`) when our signature
    // SHADOWS the inherited one. Only fires for exact-signature
    // collisions — `GetType()` shadows, but `GetType(arg)` doesn't.
    // The common collider in practice is `ToString()` returning
    // `Az*` instead of `string`.
    let arg_count = arg_sig.len();
    let needs_new = !is_static
        && match method_name.as_str() {
            "ToString" => arg_count == 0,
            "GetHashCode" => arg_count == 0,
            "GetType" => arg_count == 0,
            "Equals" => arg_count == 1,
            "MemberwiseClone" => arg_count == 0,
            _ => false,
        };
    let modifiers = if is_static {
        "public static".to_string()
    } else if needs_new {
        "public new".to_string()
    } else {
        "public".to_string()
    };

    // Decide whether the return type should be wrapped. If the FFI
    // function returns the same struct as the wrapping class, wrap it.
    let returns_self = func
        .return_type
        .as_deref()
        .map(|r| r.trim() == func.class_name)
        .unwrap_or(false);

    let idiom = classify_return(func, ir);

    // Auto-wrap non-self wrapper-class returns: an owning type, so the
    // caller can Dispose the bytes it now owns, and a value type, so the
    // methods of its class can be called on the result
    // (`info.GetBounds().GetPhysicalSize()`). A wrapper converts back to
    // the raw struct implicitly where a method takes the plain value.
    let returns_wrapper_other: Option<String> = if returns_self {
        None
    } else if matches!(idiom, ReturnIdiom::Plain) {
        func.return_type
            .as_deref()
            .map(|r| r.trim())
            .filter(|r| has_wrapper_class(r, ir))
            .map(|r| r.to_string())
    } else {
        None
    };

    // IR-side name of the Option/Result return type, used to look up
    // the matching _delete export so we can free the wrapper's outer
    // heap allocations after payload extraction.
    let option_or_result_ty = func
        .return_type
        .as_deref()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let displayed_return = cs_displayed_return(class_name, func, ir);

    builder.line(&format!(
        "{} {} {}({})",
        modifiers.as_str(),
        displayed_return,
        method_name,
        arg_sig.join(", ")
    ));
    builder.line("{");
    builder.indent();

    if !is_static {
        builder.line("if (_disposed) throw new ObjectDisposedException(nameof(_inner));");
    }

    // Auto-string-conversion pre-call lines (see the rule predicate
    // above). Emitted before any of the call-emission branches so the
    // converted AzString locals are in scope for the call expression.
    for stmt in &pre_call_lines {
        builder.line(stmt);
    }

    // Use `managed_c_symbol(func)` (the C ABI symbol NativeMethods
    // declares — the `<c_name>Struct` triple-variant for functions
    // with callback-wrapper args). `func.method_name` is snake-case
    // from api.json and produces e.g. `AzFoo_with_resolver` instead
    // of the declared `AzFoo_withResolver`.
    let call = format!(
        "NativeMethods.{}({})",
        managed_c_symbol(func),
        call_args.join(", ")
    );

    // If the method receives `self`, produce an IntPtr to a heap-copy of
    // the FFI struct. Avoid `fixed`/`unsafe` so the same emit works under
    // PowerShell's Add-Type (no /unsafe option in PS 7's Roslyn wrapper).
    // Slight alloc cost per call; we copy back on return to mirror
    // mutation through `out` semantics.
    // Only emit the marshal path when self is taken by POINTER; for
    // by-value self we already pass `_inner` directly above.
    // The app's event-loop method blocks inside the native loop for the
    // app's lifetime; flag that window so `Dispose(false)` (GC finalizer
    // thread) can skip cross-thread native deletes while it is open (see
    // __AzAppLoopState). The caller derived the set from the shared
    // app-factory shape.
    let is_app_run = event_loop_methods.contains(&func.c_name);
    if takes_self && !self_by_value {
        builder.line(&format!(
            "var __self = \
             global::System.Runtime.InteropServices.Marshal.AllocHGlobal(global::System.Runtime.InteropServices.\
             Marshal.SizeOf<{}>());",
            ffi_class_name
        ));
        if is_app_run {
            builder.line("var __prevLoop = __AzAppLoopState.Running;");
        }
        builder.line("try");
        builder.line("{");
        builder.indent();
        builder.line(&"global::System.Runtime.InteropServices.Marshal.StructureToPtr(_inner, __self, false);".to_string());
        if is_app_run {
            builder.line("__AzAppLoopState.Running = true;");
        }
        let emit_cs_consume = |b: &mut CodeBuilder, names: &[String]| {
            for n in names {
                b.line(&format!("{}.__Consume();", n));
            }
        };
        if return_cs == "void" {
            builder.line(&format!("{};", call));
            builder.line(&format!(
                "_inner = global::System.Runtime.InteropServices.Marshal.PtrToStructure<{}>(__self);",
                ffi_class_name
            ));
            emit_cs_consume(builder, &consume_after_call);
        } else if returns_self {
            builder.line(&format!("var __raw = {};", call));
            builder.line(&format!(
                "_inner = global::System.Runtime.InteropServices.Marshal.PtrToStructure<{}>(__self);",
                ffi_class_name
            ));
            emit_cs_consume(builder, &consume_after_call);
            builder.line(&format!("return new {}(__raw);", class_name));
        } else if let Some(ref wrapper) = returns_wrapper_other {
            builder.line(&format!("var __raw = {};", call));
            builder.line(&format!(
                "_inner = global::System.Runtime.InteropServices.Marshal.PtrToStructure<{}>(__self);",
                ffi_class_name
            ));
            emit_cs_consume(builder, &consume_after_call);
            builder.line(&format!("return new {}(__raw);", wrapper));
        } else {
            builder.line(&format!("var __ret = {};", call));
            builder.line(&format!(
                "_inner = global::System.Runtime.InteropServices.Marshal.PtrToStructure<{}>(__self);",
                ffi_class_name
            ));
            emit_cs_consume(builder, &consume_after_call);
            match &idiom {
                ReturnIdiom::Plain => builder.line("return __ret;"),
                ReturnIdiom::Option {
                    payload_ty,
                    ref_kind,
                } => {
                    let raw = ref_kind_field_type(payload_ty, ref_kind, ir);
                    emit_cs_option_body(builder, &raw, &option_or_result_ty, ir);
                }
                ReturnIdiom::Result {
                    payload_ty,
                    ref_kind,
                } => {
                    let raw = ref_kind_field_type(payload_ty, ref_kind, ir);
                    emit_cs_result_body(builder, &raw, &option_or_result_ty, ir);
                }
            };
        }
        builder.dedent();
        builder.line("}");
        builder.line("finally");
        builder.line("{");
        builder.indent();
        if is_app_run {
            // Restore, never clear: a nested call must not tell the
            // finalizer thread the outer loop has stopped.
            builder.line("__AzAppLoopState.Running = __prevLoop;");
        }
        builder.line("global::System.Runtime.InteropServices.Marshal.FreeHGlobal(__self);");
        builder.dedent();
        builder.line("}");
    } else if takes_self && self_by_value {
        // By-value self: simple call, no Marshal needed.
        let emit_cs_consume = |b: &mut CodeBuilder, names: &[String]| {
            for n in names {
                b.line(&format!("{}.__Consume();", n));
            }
        };
        if return_cs == "void" {
            builder.line(&format!("{};", call));
            emit_cs_consume(builder, &consume_after_call);
        } else if returns_self {
            builder.line(&format!("var __raw = {};", call));
            emit_cs_consume(builder, &consume_after_call);
            builder.line(&format!("return new {}(__raw);", class_name));
        } else if let Some(ref wrapper) = returns_wrapper_other {
            builder.line(&format!("var __raw = {};", call));
            emit_cs_consume(builder, &consume_after_call);
            builder.line(&format!("return new {}(__raw);", wrapper));
        } else {
            match &idiom {
                ReturnIdiom::Plain => {
                    if consume_after_call.is_empty() {
                        builder.line(&format!("return {};", call));
                    } else {
                        builder.line(&format!("var __ret = {};", call));
                        emit_cs_consume(builder, &consume_after_call);
                        builder.line("return __ret;");
                    }
                }
                ReturnIdiom::Option {
                    payload_ty,
                    ref_kind,
                } => {
                    let raw = ref_kind_field_type(payload_ty, ref_kind, ir);
                    builder.line(&format!("var __ret = {};", call));
                    emit_cs_consume(builder, &consume_after_call);
                    emit_cs_option_body(builder, &raw, &option_or_result_ty, ir);
                }
                ReturnIdiom::Result {
                    payload_ty,
                    ref_kind,
                } => {
                    let raw = ref_kind_field_type(payload_ty, ref_kind, ir);
                    builder.line(&format!("var __ret = {};", call));
                    emit_cs_consume(builder, &consume_after_call);
                    emit_cs_result_body(builder, &raw, &option_or_result_ty, ir);
                }
            };
        }
    } else {
        let emit_cs_consume = |b: &mut CodeBuilder, names: &[String]| {
            for n in names {
                b.line(&format!("{}.__Consume();", n));
            }
        };
        if return_cs == "void" {
            builder.line(&format!("{};", call));
            emit_cs_consume(builder, &consume_after_call);
        } else if returns_self {
            builder.line(&format!("var __raw = {};", call));
            emit_cs_consume(builder, &consume_after_call);
            builder.line(&format!("return new {}(__raw);", class_name));
        } else if let Some(ref wrapper) = returns_wrapper_other {
            builder.line(&format!("var __raw = {};", call));
            emit_cs_consume(builder, &consume_after_call);
            builder.line(&format!("return new {}(__raw);", wrapper));
        } else {
            match &idiom {
                ReturnIdiom::Plain => {
                    if consume_after_call.is_empty() {
                        builder.line(&format!("return {};", call));
                    } else {
                        builder.line(&format!("var __ret = {};", call));
                        emit_cs_consume(builder, &consume_after_call);
                        builder.line("return __ret;");
                    }
                }
                ReturnIdiom::Option {
                    payload_ty,
                    ref_kind,
                } => {
                    let raw = ref_kind_field_type(payload_ty, ref_kind, ir);
                    builder.line(&format!("var __ret = {};", call));
                    emit_cs_consume(builder, &consume_after_call);
                    emit_cs_option_body(builder, &raw, &option_or_result_ty, ir);
                }
                ReturnIdiom::Result {
                    payload_ty,
                    ref_kind,
                } => {
                    let raw = ref_kind_field_type(payload_ty, ref_kind, ir);
                    builder.line(&format!("var __ret = {};", call));
                    emit_cs_consume(builder, &consume_after_call);
                    emit_cs_result_body(builder, &raw, &option_or_result_ty, ir);
                }
            };
        }
    }

    builder.dedent();
    builder.line("}");
    builder.blank();
}

// ============================================================================
// Tagged-union helper class
// ============================================================================

fn emit_union_helper(builder: &mut CodeBuilder, e: &EnumDef, ir: &CodegenIR) {
    let class_name = sanitize_class_name(&e.name);
    let ffi_name = ffi_type_name(&e.name);
    let tag_name = format!("{}_Tag", ffi_name);

    if !e.doc.is_empty() {
        for d in &e.doc {
            builder.line(&format!("/// <summary>{}</summary>", xml_escape(d)));
        }
    }

    builder.line(&format!("public static class {}Helpers", class_name));
    builder.line("{");
    builder.indent();

    for v in &e.variants {
        match &v.kind {
            EnumVariantKind::Unit => {
                let pascal = snake_to_pascal(&v.name);
                builder.line(&format!(
                    "/// <summary>Construct the {}.{} variant.</summary>",
                    e.name, v.name
                ));
                // libazul exports a constructor for the unit variants too
                // (`AzAccessibilityAction_blur`). Calling it keeps the C
                // ABI the single author of the union's layout — writing
                // the tag from C# assumes the discriminant is where the
                // emitted struct says it is, and re-implements a function
                // that already exists.
                if let Some(ctor) = ir.variant_constructor(&e.name, &v.name) {
                    builder.line(&format!(
                        "public static {} {}() => NativeMethods.{}();",
                        ffi_name,
                        pascal,
                        managed_c_symbol(ctor)
                    ));
                    builder.blank();
                    continue;
                }
                builder.line(&format!("public static {} {}()", ffi_name, pascal));
                builder.line("{");
                builder.indent();
                builder.line(&format!("var u = new {}();", ffi_name));
                // Set tag on the variant's payload struct slot.
                let variant_field = sanitize_identifier(&v.name);
                builder.line(&format!(
                    "u.{}.tag = {}.{};",
                    variant_field,
                    tag_name,
                    sanitize_identifier(&v.name)
                ));
                builder.line("return u;");
                builder.dedent();
                builder.line("}");
                builder.blank();
            }
            EnumVariantKind::Tuple(_) | EnumVariantKind::Struct(_) => {
                // A payload variant: the C constructor libazul exports for it
                // (`Az{Enum}_{variant}(payload)`) builds the tagged union.
                let Some(ctor) = ir.variant_constructor(&e.name, &v.name) else {
                    continue;
                };
                let params: Vec<String> = ctor
                    .args
                    .iter()
                    .map(|a| format!("{} {}", map_type_to_csharp(&a.type_name, ir), sanitize_identifier(&a.name)))
                    .collect();
                let names: Vec<String> = ctor.args.iter().map(|a| sanitize_identifier(&a.name)).collect();
                builder.line(&format!(
                    "/// <summary>Construct the {}.{} variant.</summary>",
                    e.name, v.name
                ));
                builder.line(&format!(
                    "public static {} {}({}) => NativeMethods.{}({});",
                    ffi_name,
                    snake_to_pascal(&v.name),
                    params.join(", "),
                    super::super::managed_host_invoker::managed_c_symbol(ctor),
                    names.join(", ")
                ));
                builder.blank();

                // The payload of the raw overload is the plain `Az*` struct,
                // which a wrapper class cannot give up: `.Raw` copies it and
                // leaves the class armed to free it a second time. An OWNING
                // wrapper (`RibbonButton`) therefore gets an overload that
                // moves it in with `__Take()`, like every method argument
                // of that type does.
                let is_string = |t: &str| {
                    ir.find_struct(t.trim())
                        .is_some_and(|s| matches!(s.category, TypeCategory::String))
                };
                let moves_wrapper = |a: &FunctionArg| {
                    matches!(a.ref_kind, ArgRefKind::Owned)
                        && !is_string(&a.type_name)
                        && is_owning_wrapper(a.type_name.trim(), ir)
                };
                if ctor.args.iter().any(moves_wrapper) {
                    let wrapped_params: Vec<String> = ctor
                        .args
                        .iter()
                        .map(|a| {
                            let ty = if moves_wrapper(a) {
                                sanitize_class_name(a.type_name.trim())
                            } else {
                                map_type_to_csharp(&a.type_name, ir)
                            };
                            format!("{} {}", ty, sanitize_identifier(&a.name))
                        })
                        .collect();
                    let wrapped_names: Vec<String> = ctor
                        .args
                        .iter()
                        .map(|a| {
                            if moves_wrapper(a) {
                                format!("{}.__Take()", sanitize_identifier(&a.name))
                            } else {
                                sanitize_identifier(&a.name)
                            }
                        })
                        .collect();
                    builder.line(&format!(
                        "/// <summary>Construct the {}.{} variant; the payload object is moved in.</summary>",
                        e.name, v.name
                    ));
                    builder.line(&format!(
                        "public static {} {}({}) => NativeMethods.{}({});",
                        ffi_name,
                        snake_to_pascal(&v.name),
                        wrapped_params.join(", "),
                        super::super::managed_host_invoker::managed_c_symbol(ctor),
                        wrapped_names.join(", ")
                    ));
                    builder.blank();
                }
            }
        }
    }

    builder.dedent();
    builder.line("}");
    builder.blank();
}

// ============================================================================
// Helpers
// ============================================================================

/// Pick a safe C# class name. We use the IR type name verbatim (no `Az`
/// prefix) because the wrapper lives inside `namespace Azul`.
pub(super) fn sanitize_class_name(raw: &str) -> String {
    sanitize_identifier(raw)
}

/// Convert an api.json method name (typically already camelCase) to a
/// PascalCase C# method name, with a few special-casings.
///
/// `pub(super)` so managed.rs can name a method this file emitted (the
/// callback log sink) without re-deriving the spelling and drifting from it.
pub(super) fn idiomatic_method_name(method_name: &str) -> String {
    // Treat `new` specially — C# `new` is a keyword, surface it as
    // `Create` on the wrapper class.
    if method_name == "new" {
        return "Create".to_string();
    }

    // If it's already in lowerCamelCase or snake_case, normalise.
    if method_name.contains('_') {
        snake_to_pascal(method_name)
    } else {
        // Capitalise the first character.
        let mut chars = method_name.chars();
        match chars.next() {
            Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        }
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::super::ir::{FieldDef, FunctionArg};
    use super::*;

    fn field(name: &str, ty: &str, rk: FieldRefKind) -> FieldDef {
        FieldDef {
            name: name.into(),
            type_name: ty.into(),
            doc: None,
            is_public: true,
            ref_kind: rk,
        }
    }

    fn strukt(name: &str, category: TypeCategory, fields: Vec<FieldDef>) -> StructDef {
        StructDef {
            name: name.into(),
            doc: vec![],
            fields,
            external_path: None,
            module: "test".into(),
            derives: vec![],
            has_explicit_derive: false,
            custom_impls: vec![],
            is_boxed: false,
            repr: Some("C".into()),
            is_send_safe: true,
            generic_params: vec![],
            traits: Default::default(),
            category,
            dependencies: vec![],
            sort_order: 0,
            needs_forward_decl: false,
            callback_wrapper_info: None,
        }
    }

    fn arg(name: &str, ty: &str, rk: ArgRefKind) -> FunctionArg {
        FunctionArg {
            name: name.into(),
            type_name: ty.into(),
            ref_kind: rk,
            doc: None,
            callback_info: None,
        }
    }

    pub(crate) fn func(
        class: &str,
        method: &str,
        kind: FunctionKind,
        args: Vec<FunctionArg>,
        ret: Option<&str>,
    ) -> FunctionDef {
        FunctionDef {
            c_name: format!("Az{}_{}", class, method),
            class_name: class.into(),
            method_name: method.into(),
            kind,
            args,
            return_type: ret.map(str::to_string),
            fn_body: Some("body".into()),
            doc: vec![],
            is_const: false,
            is_unsafe: false,
        }
    }

    /// `_delete` + `_clone` for a heap-owning class. Their receiver is
    /// named `instance`, as in api.json (not the class' receiver name).
    fn owning(ir: &mut CodegenIR, class: &str) {
        let recv = "instance";
        ir.functions.push(func(
            class,
            "delete",
            FunctionKind::Delete,
            vec![arg(recv, class, ArgRefKind::RefMut)],
            None,
        ));
        ir.functions.push(func(
            class,
            "clone",
            FunctionKind::DeepCopy,
            vec![arg(recv, class, ArgRefKind::Ref)],
            Some(class),
        ));
    }

    /// The field-access fixture the C#, PowerShell and Go tests of this wave
    /// share: the window-options chain (WindowCreateOptions.window_state ->
    /// FullWindowState.title / .size -> WindowSize.dimensions),
    /// CheckBoxState.checked, TextInputState.text (next to a `get_text`
    /// method) and a Label whose `text` field collides with a method of the
    /// same name.
    pub(crate) fn field_fixture_ir() -> CodegenIR {
        let mut ir = CodegenIR::new();
        let vec_fields = |elem: &str, dtor: &str| {
            vec![
                field("ptr", elem, FieldRefKind::Ptr),
                field("len", "usize", FieldRefKind::Owned),
                field("cap", "usize", FieldRefKind::Owned),
                field("destructor", dtor, FieldRefKind::Owned),
            ]
        };
        ir.structs.push(strukt("U8Vec", TypeCategory::Vec, vec_fields("u8", "U8VecDestructor")));
        ir.structs.push(strukt("U32Vec", TypeCategory::Vec, vec_fields("u32", "U32VecDestructor")));
        ir.structs.push(strukt(
            "String",
            TypeCategory::String,
            vec![field("vec", "U8Vec", FieldRefKind::Owned)],
        ));
        ir.structs.push(strukt(
            "LogicalSize",
            TypeCategory::default(),
            vec![
                field("width", "f32", FieldRefKind::Owned),
                field("height", "f32", FieldRefKind::Owned),
            ],
        ));
        ir.structs.push(strukt(
            "WindowSize",
            TypeCategory::default(),
            vec![
                field("dimensions", "LogicalSize", FieldRefKind::Owned),
                field("dpi", "u32", FieldRefKind::Owned),
            ],
        ));
        ir.structs.push(strukt(
            "FullWindowState",
            TypeCategory::default(),
            vec![
                field("title", "String", FieldRefKind::Owned),
                field("size", "WindowSize", FieldRefKind::Owned),
                field("window_focused", "bool", FieldRefKind::Owned),
            ],
        ));
        ir.structs.push(strukt(
            "WindowCreateOptions",
            TypeCategory::default(),
            vec![
                field("window_state", "FullWindowState", FieldRefKind::Owned),
                field("size_to_content", "bool", FieldRefKind::Owned),
            ],
        ));
        ir.structs.push(strukt(
            "CheckBoxState",
            TypeCategory::default(),
            vec![field("checked", "bool", FieldRefKind::Owned)],
        ));
        ir.structs.push(strukt(
            "TextInputState",
            TypeCategory::default(),
            vec![field("text", "U32Vec", FieldRefKind::Owned)],
        ));
        ir.structs.push(strukt(
            "Label",
            TypeCategory::default(),
            vec![field("text", "String", FieldRefKind::Owned)],
        ));
        ir.structs.push(strukt("App", TypeCategory::default(), vec![]));
        for class in [
            "U8Vec",
            "U32Vec",
            "String",
            "FullWindowState",
            "WindowCreateOptions",
            "TextInputState",
            "Label",
            "App",
        ] {
            owning(&mut ir, class);
        }
        ir.functions.push(func(
            "CheckBoxState",
            "create",
            FunctionKind::Constructor,
            vec![arg("checked", "bool", ArgRefKind::Owned)],
            Some("CheckBoxState"),
        ));
        ir.functions.push(func(
            "TextInputState",
            "get_text",
            FunctionKind::Method,
            vec![arg("text_input_state", "TextInputState", ArgRefKind::Ref)],
            Some("U32Vec"),
        ));
        ir.functions.push(func(
            "Label",
            "text",
            FunctionKind::Method,
            vec![arg("label", "Label", ArgRefKind::Ref)],
            Some("String"),
        ));
        ir.functions.push(func(
            "WindowCreateOptions",
            "create",
            FunctionKind::Constructor,
            vec![arg("title", "String", ArgRefKind::Owned)],
            Some("WindowCreateOptions"),
        ));
        ir.functions.push(func(
            "WindowCreateOptions",
            "default",
            FunctionKind::Default,
            vec![],
            Some("WindowCreateOptions"),
        ));
        ir.functions.push(func(
            "App",
            "run",
            FunctionKind::Method,
            vec![
                arg("app", "App", ArgRefKind::RefMut),
                arg("root_window", "WindowCreateOptions", ArgRefKind::Owned),
                arg("label", "String", ArgRefKind::Owned),
                arg("size", "WindowSize", ArgRefKind::Owned),
            ],
            None,
        ));
        ir
    }

    fn gen() -> String {
        let ir = field_fixture_ir();
        let mut b = CodeBuilder::new("    ");
        generate_wrappers(&mut b, &ir, &CodegenConfig::c_header()).expect("wrappers");
        b.finish()
    }

    /// The text of `class Name` up to the next top-level class.
    fn class_body(out: &str, name: &str) -> String {
        let head = format!("public sealed class {} ", name);
        let head_nl = format!("public sealed class {}\n", name);
        let start = out
            .find(&head)
            .or_else(|| out.find(&head_nl))
            .unwrap_or_else(|| panic!("no class {name}:\n{out}"));
        let rest = &out[start + head.len()..];
        let end = rest.find("\npublic sealed class ").unwrap_or(rest.len());
        rest[..end].to_string()
    }

    fn before(hay: &str, a: &str, b: &str) -> bool {
        match (hay.find(a), hay.find(b)) {
            (Some(x), Some(y)) => x < y,
            _ => false,
        }
    }

    #[test]
    fn a_string_field_is_read_without_consuming_it_and_written_after_freeing_the_old_string() {
        let out = gen();
        let c = class_body(&out, "FullWindowState");
        assert!(c.contains("public string Title\n"), "{c}");
        assert!(c.contains("return __AzField.ReadString(_inner.title);"), "{c}");
        assert!(c.contains("var __nv = __AzField.MakeString(value);"), "{c}");
        assert!(
            before(
                &c,
                "__AzDerive.Consume(_inner.title, NativeMethods.AzString_delete);",
                "_inner.title = __nv;"
            ),
            "the old title must be released before the new one is stored:\n{c}"
        );
        assert!(out.contains("internal static class __AzField"), "{out}");
    }

    #[test]
    fn a_heap_owning_field_is_a_live_view_and_its_setter_deletes_the_old_value_then_consumes_the_new()
    {
        let out = gen();
        let c = class_body(&out, "WindowCreateOptions");
        assert!(c.contains("public FullWindowState WindowState\n"), "{c}");
        assert!(c.contains("return global::Azul.FullWindowState.__View(() =>"), "{c}");
        assert!(c.contains("return ref _inner.window_state;"), "{c}");
        assert!(c.contains("var __nv = value.__Take();"), "{c}");
        assert!(
            before(
                &c,
                "__AzDerive.Consume(_inner.window_state, NativeMethods.AzFullWindowState_delete);",
                "_inner.window_state = __nv;"
            ),
            "{c}"
        );
    }

    #[test]
    fn an_owning_class_can_be_a_view_into_its_parent_and_moves_out_through_take() {
        let out = gen();
        let c = class_body(&out, "FullWindowState");
        assert!(c.contains("private ref AzFullWindowState _inner"), "{c}");
        assert!(c.contains("if (__view != null) return ref __view();"), "{c}");
        assert!(
            c.contains("internal static FullWindowState __View(__AzRef<AzFullWindowState> slot)"),
            "{c}"
        );
        assert!(c.contains("internal AzFullWindowState __Take()"), "{c}");
        // A borrowed value (a view, a callback argument) is deep-copied,
        // an owned one is moved and its finalizer disarmed.
        assert!(
            c.contains(
                "if (_borrowed) return __AzDerive.Call<AzFullWindowState, \
                 AzFullWindowState>(_inner, NativeMethods.AzFullWindowState_clone);"
            ),
            "{c}"
        );
        assert!(out.contains("internal delegate ref T __AzRef<T>();"), "{out}");
    }

    #[test]
    fn a_bool_field_is_a_read_write_property() {
        let out = gen();
        let c = class_body(&out, "CheckBoxState");
        assert!(c.contains("public bool Checked\n"), "{c}");
        assert!(c.contains("return _inner.@checked;"), "{c}");
        assert!(c.contains("_inner.@checked = value;"), "{c}");
    }

    #[test]
    fn a_pod_struct_field_is_a_copy_that_is_assigned_back_whole() {
        let out = gen();
        let c = class_body(&out, "FullWindowState");
        assert!(c.contains("public AzWindowSize Size\n"), "{c}");
        assert!(c.contains("return _inner.size;"), "{c}");
        assert!(c.contains("_inner.size = value;"), "{c}");
        assert!(!c.contains("Consume(_inner.size"), "a POD field owns nothing:\n{c}");
    }

    #[test]
    fn a_method_of_the_same_name_wins_but_the_field_stays_writable() {
        let out = gen();
        let label = class_body(&out, "Label");
        assert!(label.contains("public String Text()"), "{label}");
        assert!(!label.contains("public string Text\n"), "{label}");
        assert!(label.contains("public void SetText(string value)"), "{label}");
        // `get_text` does not collide with the `Text` property.
        let tis = class_body(&out, "TextInputState");
        assert!(tis.contains("public U32Vec GetText()"), "{tis}");
        assert!(tis.contains("public U32Vec Text\n"), "{tis}");
    }

    #[test]
    fn vec_and_string_classes_expose_no_field_properties() {
        let out = gen();
        assert!(!class_body(&out, "U8Vec").contains("public UIntPtr Len"), "{out}");
        assert!(!class_body(&out, "String").contains("public AzU8Vec Vec"), "{out}");
    }
}
