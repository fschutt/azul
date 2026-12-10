//! Ruby FFI type emission.
//!
//! Translates IR types into:
//! - simple/unit enums      → `module ENUM_NAME; FOO = 0; BAR = 1; end`
//! - structs                → `class AzFoo < FFI::Struct; layout :x, :int, ...; end`
//! - tagged unions          → `class AzFoo < FFI::Struct; layout :tag, :int, :payload,
//!   AzFooPayload; end` `class AzFooPayload < FFI::Union; layout :variant1, ...; end`
//! - callback typedefs      → `callback :az_foo_cb, [:pointer, :int], :pointer`
//!
//! Filtering: skips types with `TypeCategory` Recursive / GenericTemplate.
//! A generic template (`CssPropertyValue<T>`) has no C ABI of its own, so
//! the output records which concrete instantiations stand in for it rather
//! than claiming a gap; anything else that is skipped is a real gap and
//! keeps its `# SKIPPED: <reason>` marker.

use super::super::{
    config::CodegenConfig,
    generator::CodeBuilder,
    ir::{
        CallbackTypedefDef, CodegenIR, EnumDef, EnumVariantKind, FieldDef, FieldRefKind,
        MonomorphizedKind, MonomorphizedTypeDef, StructDef, TypeAliasDef, TypeCategory,
    },
};

// ============================================================================
// Public API
// ============================================================================

/// Emit `class AzFoo < FFI::Struct; end` / `class AzFoo < FFI::Union; end`
/// forward declarations so subsequent layouts can reference any type in any
/// order (FFI requires the class to exist before using `Foo.by_value`).
pub fn emit_forward_declarations(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    builder.line("# --- Forward declarations -------------------------------------");
    for s in &ir.structs {
        if !should_emit_struct(s, config) {
            continue;
        }
        let name = config.apply_prefix(&s.name);
        builder.line(&format!("class {} < FFI::Struct; end", name));
    }
    for e in &ir.enums {
        if !should_emit_enum(e, config) {
            continue;
        }
        if !e.is_union {
            continue;
        }
        let name = config.apply_prefix(&e.name);
        builder.line(&format!("class {} < FFI::Struct; end", name));
        builder.line(&format!("class {}Payload < FFI::Union; end", name));
    }
    // Monomorphized type aliases also need forward declarations so the
    // later `class AzFoo; layout(...); end` reopen works (otherwise the
    // class doesn't extend FFI::Struct and `layout` is undefined).
    for ta in &ir.type_aliases {
        if !config.should_include_type(&ta.name) {
            continue;
        }
        let Some(ref md) = ta.monomorphized_def else {
            continue;
        };
        let name = config.apply_prefix(&ta.name);
        match &md.kind {
            MonomorphizedKind::SimpleEnum { .. } => {
                // Emitted as a Ruby module — no forward declaration needed.
            }
            MonomorphizedKind::Struct { .. } => {
                builder.line(&format!("class {} < FFI::Struct; end", name));
            }
            MonomorphizedKind::TaggedUnion { .. } => {
                builder.line(&format!("class {} < FFI::Struct; end", name));
                builder.line(&format!("class {}Payload < FFI::Union; end", name));
            }
        }
    }
    builder.blank();
}

/// Emit unit enums as Ruby constant modules.
/// Ruby has no native enum type, so we use `module Foo; A = 0; B = 1; end`,
/// which is the idiomatic FFI-gem pattern.
pub fn emit_simple_enums(builder: &mut CodeBuilder, ir: &CodegenIR, config: &CodegenConfig) {
    builder.line("# --- Unit enums (constants) -----------------------------------");
    for e in &ir.enums {
        if !should_emit_enum(e, config) {
            continue;
        }
        if e.is_union {
            continue;
        }
        let name = config.apply_prefix(&e.name);
        builder.line(&format!("module {}", name));
        builder.indent();
        for (idx, v) in e.variants.iter().enumerate() {
            let const_name = ruby_const_name(&v.name);
            builder.line(&format!("{} = {}", const_name, idx));
        }
        builder.dedent();
        builder.line("end");
    }
    builder.blank();
}

/// Emit user-facing aliases that surface the per-enum constants at
/// `Azul::<EnumName>::Variant` rather than the verbose
/// `Azul::Native::Az<EnumName>::Variant` path. Lets hello-worlds
/// write `Azul::Update::RefreshDom` directly.
///
/// Only unit-only enums are aliased — tagged unions are exposed via
/// wrapper classes elsewhere.
pub fn emit_user_facing_enum_aliases(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    builder.line("# --- User-facing enum aliases (Azul::Update, etc.) ------------");
    for e in &ir.enums {
        if !should_emit_enum(e, config) {
            continue;
        }
        if e.is_union {
            continue;
        }
        let prefixed = config.apply_prefix(&e.name);
        let plain = &e.name;
        builder.line(&format!("{} = Native::{}", plain, prefixed));
    }
    builder.blank();
}

/// Emit `callback :name, [args], :return` declarations for every
/// callback typedef. These give us idiomatic function-pointer types.
pub fn emit_callback_typedefs(builder: &mut CodeBuilder, ir: &CodegenIR, config: &CodegenConfig) {
    builder.line("# --- Callback typedefs ----------------------------------------");
    for cb in &ir.callback_typedefs {
        emit_callback_typedef(builder, cb, config);
    }
    builder.blank();
}

/// Emit `class AzFoo; layout(:field, :type, ...); end` for every struct.
/// Emission must follow topological order: `Bar.by_value` used as a field
/// type requires `Bar`'s layout already to have been called. FFI's
/// forward-declared `class Bar < FFI::Struct; end` is not enough — calling
/// `.by_value` on it before `layout(...)` raises
///   wrong type in @layout ivar (expected FFI::StructLayout) (TypeError).
pub fn emit_struct_layouts(builder: &mut CodeBuilder, ir: &CodegenIR, config: &CodegenConfig) {
    builder.line("# --- Struct layouts -------------------------------------------");
    let mut sorted: Vec<&StructDef> = ir.structs.iter().collect();
    sorted.sort_by_key(|s| s.sort_order);
    for s in sorted {
        if !should_emit_struct(s, config) {
            match generic_template_note(&s.name, &s.generic_params, ir, config) {
                Some(note) => note.iter().for_each(|l| builder.line(l)),
                None => emit_skip_marker(builder, &s.name, &skip_reason_struct(s)),
            }
            continue;
        }
        emit_struct_layout(builder, s, config, ir);
    }
    builder.blank();
}

/// Emit struct layouts AND tagged-union layouts interleaved by their
/// shared `sort_order`. Replaces calling `emit_struct_layouts` and
/// `emit_tagged_unions` separately, because each kind can reference
/// the other via `Foo.by_value` and FFI requires the target type's
/// layout to be set before `.by_value` is called.
pub fn emit_typedefs_in_sort_order(
    builder: &mut CodeBuilder,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    enum Item<'a> {
        Struct(&'a StructDef),
        Union(&'a EnumDef),
        MonoAlias(&'a TypeAliasDef, &'a MonomorphizedTypeDef),
    }
    let mut items: Vec<(usize, Item)> = Vec::new();
    for s in &ir.structs {
        items.push((s.sort_order, Item::Struct(s)));
    }
    for e in &ir.enums {
        if e.is_union {
            items.push((e.sort_order, Item::Union(e)));
        }
    }
    for ta in &ir.type_aliases {
        if let Some(ref md) = ta.monomorphized_def {
            items.push((ta.sort_order, Item::MonoAlias(ta, md)));
        }
    }
    items.sort_by_key(|(ord, _)| *ord);
    builder.line("# --- Struct + tagged-union layouts (topologically ordered) ----");
    for (_, item) in items {
        match item {
            Item::Struct(s) => {
                if !should_emit_struct(s, config) {
                    match generic_template_note(&s.name, &s.generic_params, ir, config) {
                        Some(note) => note.iter().for_each(|l| builder.line(l)),
                        None => emit_skip_marker(builder, &s.name, &skip_reason_struct(s)),
                    }
                    continue;
                }
                emit_struct_layout(builder, s, config, ir);
            }
            Item::Union(e) => {
                if !should_emit_enum(e, config) {
                    match generic_template_note(&e.name, &e.generic_params, ir, config) {
                        Some(note) => note.iter().for_each(|l| builder.line(l)),
                        None => emit_skip_marker(builder, &e.name, &skip_reason_enum(e)),
                    }
                    continue;
                }
                emit_tagged_union(builder, e, config, ir);
            }
            Item::MonoAlias(ta, md) => {
                if !config.should_include_type(&ta.name) {
                    continue;
                }
                emit_monomorphized_alias(builder, ta, md, config, ir);
            }
        }
    }
    builder.blank();
}

/// Emit a monomorphized type alias (e.g. `PhysicalPositionI32 =
/// PhysicalPosition<i32>`) as a concrete Ruby FFI definition.
/// Mirrors C# / Java / Kotlin / Node monomorphized emission.
fn emit_monomorphized_alias(
    builder: &mut CodeBuilder,
    ta: &TypeAliasDef,
    md: &MonomorphizedTypeDef,
    config: &CodegenConfig,
    ir: &CodegenIR,
) {
    let name = config.apply_prefix(&ta.name);
    match &md.kind {
        MonomorphizedKind::SimpleEnum { variants, .. } => {
            // Unit-enum monomorphization → integer constants module.
            builder.line(&format!("module {}", name));
            builder.indent();
            for (idx, v) in variants.iter().enumerate() {
                let const_name = ruby_const_name(v);
                builder.line(&format!("{} = {}", const_name, idx));
            }
            builder.dedent();
            builder.line("end");
        }
        MonomorphizedKind::Struct { fields } => {
            if fields.is_empty() {
                builder.line(&format!("class {}", name));
                builder.indent();
                builder.line("layout :_dummy, :uint8");
                builder.dedent();
                builder.line("end");
                return;
            }
            builder.line(&format!("class {}", name));
            builder.indent();
            builder.line("layout(");
            builder.indent();
            let last_idx = fields.len() - 1;
            for (i, field) in fields.iter().enumerate() {
                let trailing = if i == last_idx { "" } else { "," };
                let ruby_type = field_to_ruby_ffi_type(field, config, ir);
                let field_name = ruby_field_name(&field.name);
                builder.line(&format!(":{}, {}{}", field_name, ruby_type, trailing));
            }
            builder.dedent();
            builder.line(")");
            builder.dedent();
            builder.line("end");
        }
        MonomorphizedKind::TaggedUnion { variants, .. } => {
            // Tag constants module
            builder.line(&format!("module {}_Tag", name));
            builder.indent();
            for (idx, v) in variants.iter().enumerate() {
                let const_name = ruby_const_name(&v.name);
                builder.line(&format!("{} = {}", const_name, idx));
            }
            builder.dedent();
            builder.line("end");

            // Variant payload structs.
            let payload_name = format!("{}Payload", name);
            for v in variants {
                let v_struct_name = format!("{}Variant{}", name, v.name);
                builder.line(&format!("class {} < FFI::Struct", v_struct_name));
                builder.indent();
                if let Some(ref payload_ty) = v.payload_type {
                    builder.line("layout(");
                    builder.indent();
                    let ruby_ty =
                        type_with_ref_to_ruby(payload_ty, v.payload_ref_kind, config, ir, false);
                    builder.line(&format!(":payload, {}", ruby_ty));
                    builder.dedent();
                    builder.line(")");
                } else {
                    builder.line("layout :_dummy, :uint8");
                }
                builder.dedent();
                builder.line("end");
            }

            // Union payload.
            builder.line(&format!("class {} < FFI::Union", payload_name));
            builder.indent();
            builder.line("layout(");
            builder.indent();
            let last = variants.len().saturating_sub(1);
            for (i, v) in variants.iter().enumerate() {
                let trailing = if i == last { "" } else { "," };
                let v_struct_name = format!("{}Variant{}", name, v.name);
                let field = ruby_field_name(&v.name);
                builder.line(&format!(
                    ":{}, {}.by_value{}",
                    field, v_struct_name, trailing
                ));
            }
            builder.dedent();
            builder.line(")");
            builder.dedent();
            builder.line("end");

            // Outer struct holding tag + payload. Tag is `:uint8` to
            // match the C ABI's `#[repr(C, u8)]` — a 4-byte tag here
            // would shift payload offsets on small-aligned variants.
            // (Same recurring bug class fixed for the EnumDef path in
            // commit 78fa2de9b.)
            builder.line(&format!("class {}", name));
            builder.indent();
            builder.line("layout(");
            builder.indent();
            builder.line(":tag, :uint8,");
            builder.line(&format!(":payload, {}.by_value", payload_name));
            builder.dedent();
            builder.line(")");
            builder.dedent();
            builder.line("end");
        }
    }
}

/// Emit tagged unions: a wrapper FFI::Struct with `:tag` + `:payload` and a
/// matching FFI::Union holding each variant's payload struct.
pub fn emit_tagged_unions(builder: &mut CodeBuilder, ir: &CodegenIR, config: &CodegenConfig) {
    builder.line("# --- Tagged unions --------------------------------------------");
    for e in &ir.enums {
        if !should_emit_enum(e, config) {
            match generic_template_note(&e.name, &e.generic_params, ir, config) {
                Some(note) => note.iter().for_each(|l| builder.line(l)),
                None => emit_skip_marker(builder, &e.name, &skip_reason_enum(e)),
            }
            continue;
        }
        if !e.is_union {
            continue;
        }
        emit_tagged_union(builder, e, config, ir);
    }
    builder.blank();
}

// ============================================================================
// Filtering / skip-reason helpers
// ============================================================================

pub(crate) fn should_emit_struct(s: &StructDef, config: &CodegenConfig) -> bool {
    if !config.should_include_type(&s.name) {
        return false;
    }
    if !s.generic_params.is_empty() {
        return false;
    }
    // VecRef + DestructorOrClone categories are referenced as field
    // types from Vec wrappers; keep their layouts emitted to match the
    // C / Java / C# / Node generators (Phase 1 codegen rehab).
    !matches!(
        s.category,
        TypeCategory::Recursive | TypeCategory::GenericTemplate
    )
}

pub(crate) fn should_emit_enum(e: &EnumDef, config: &CodegenConfig) -> bool {
    if !config.should_include_type(&e.name) {
        return false;
    }
    if !e.generic_params.is_empty() {
        return false;
    }
    // VecRef + DestructorOrClone enums are referenced from Vec wrapper
    // structs; keep their definitions emitted (Phase 1 codegen rehab —
    // same fix the Lisp generator applied).
    !matches!(
        e.category,
        TypeCategory::Recursive | TypeCategory::GenericTemplate
    )
}

/// A generic template (`PhysicalSize<T>`, `CssPropertyValue<T>`) has no C
/// ABI of its own — `azul.h` declares no `AzPhysicalSize`, only the
/// instantiations `#[repr(C)]` produced from it. Nothing is being given up
/// when we emit no layout for the template, so the output says which
/// concrete types stand in for it instead of claiming a gap.
///
/// Returns `None` for a type that is not a generic template; that one IS a
/// gap and keeps its marker.
fn generic_template_note(
    name: &str,
    generic_params: &[String],
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Option<Vec<String>> {
    if generic_params.is_empty() {
        return None;
    }
    let head = format!("{}<{}>", name, generic_params.join(", "));
    // Every alias that monomorphizes this template. `ir.type_aliases`
    // carries the substituted definition; `emit_monomorphized_alias`
    // emitted it under the alias's own name.
    let instantiations: Vec<String> = ir
        .type_aliases
        .iter()
        .filter(|ta| ta.target == name && ta.monomorphized_def.is_some())
        .map(|ta| config.apply_prefix(&ta.name))
        .collect();
    if instantiations.is_empty() {
        return Some(vec![format!(
            "# {} is a generic template with no C ABI of its own, and api.json instantiates it \
             nowhere.",
            head
        )]);
    }
    let mut out = vec![format!(
        "# {} is a generic template: no C ABI of its own. Its {} instantiation(s) are emitted",
        head,
        instantiations.len()
    )];
    // `CssPropertyValue<T>` has 180 of them; wrap the list instead of
    // writing one unreadable kilometre-long comment.
    out.push("# as concrete layouts:".to_string());
    let mut line = String::from("#  ");
    for inst in &instantiations {
        if line.len() + inst.len() + 2 > 96 {
            out.push(std::mem::replace(&mut line, String::from("#  ")));
        }
        line.push(' ');
        line.push_str(inst);
        line.push(',');
    }
    // Drop the trailing comma of the last line and close the sentence.
    if line.ends_with(',') {
        line.pop();
        line.push('.');
    }
    out.push(line);
    Some(out)
}

fn skip_reason_struct(s: &StructDef) -> String {
    format!("category={}", s.category.description())
}

fn skip_reason_enum(e: &EnumDef) -> String {
    format!("category={}", e.category.description())
}

fn emit_skip_marker(builder: &mut CodeBuilder, name: &str, reason: &str) {
    builder.line(&format!("# SKIPPED: {} ({})", name, reason));
}

// ============================================================================
// Struct emission
// ============================================================================

fn emit_struct_layout(
    builder: &mut CodeBuilder,
    s: &StructDef,
    config: &CodegenConfig,
    ir: &CodegenIR,
) {
    let name = config.apply_prefix(&s.name);

    if s.fields.is_empty() {
        // FFI requires a non-empty layout. Use a single dummy byte to keep the
        // ABI predictable on the Ruby side.
        builder.line(&format!("class {}", name));
        builder.indent();
        builder.line("layout :_dummy, :uint8");
        builder.dedent();
        builder.line("end");
        return;
    }

    builder.line(&format!("class {}", name));
    builder.indent();
    builder.line("layout(");
    builder.indent();
    let last_idx = s.fields.len() - 1;
    for (i, field) in s.fields.iter().enumerate() {
        let trailing = if i == last_idx { "" } else { "," };
        let ruby_type = field_to_ruby_ffi_type(field, config, ir);
        let field_name = ruby_field_name(&field.name);
        builder.line(&format!(":{}, {}{}", field_name, ruby_type, trailing));
    }
    builder.dedent();
    builder.line(")");

    // AzVec<T>.to_a — host-array accessor. Mirrors lang_java.
    if s.category == TypeCategory::Vec {
        emit_vec_to_a_ruby(builder, s);
    }

    builder.dedent();
    builder.line("end");
}

fn emit_vec_to_a_ruby(builder: &mut CodeBuilder, s: &StructDef) {
    let Some(ptr_field) = s.fields.iter().find(|f| f.name == "ptr") else {
        return;
    };
    let elem_rust = ptr_field.type_name.trim();
    // Ruby FFI has typed pointer readers via `read_array_of_<type>`.
    let reader = match elem_rust {
        "u8" => Some("read_array_of_uint8"),
        "u16" => Some("read_array_of_uint16"),
        "u32" => Some("read_array_of_uint32"),
        "u64" => Some("read_array_of_uint64"),
        "i8" => Some("read_array_of_int8"),
        "i16" => Some("read_array_of_int16"),
        "i32" => Some("read_array_of_int32"),
        "i64" => Some("read_array_of_int64"),
        "f32" => Some("read_array_of_float"),
        "f64" => Some("read_array_of_double"),
        _ => None,
    };
    builder.line("# Decode the wrapped elements into a Ruby Array.");
    builder.line("def to_a");
    builder.indent();
    builder.line("return [] if self[:len].zero? || self[:ptr].null?");
    if let Some(reader) = reader {
        builder.line(&format!("self[:ptr].{}(self[:len])", reader));
    } else {
        builder.line("# Struct element — read each as a fresh FFI::Struct.");
        builder.line("size = self.class.const_get(:LAYOUT).fields.first.size rescue 0");
        builder.line("# Fallback: scan slot-by-slot. Users can also poke self[:ptr] directly.");
        builder.line("(0...self[:len]).map { |i| self[:ptr] + i * size }");
    }
    builder.dedent();
    builder.line("end");
}

// ============================================================================
// Tagged union emission
// ============================================================================

fn emit_tagged_union(
    builder: &mut CodeBuilder,
    e: &EnumDef,
    config: &CodegenConfig,
    ir: &CodegenIR,
) {
    let name = config.apply_prefix(&e.name);
    let payload_name = format!("{}Payload", name);

    // Tag constants module
    builder.line(&format!("module {}_Tag", name));
    builder.indent();
    for (idx, v) in e.variants.iter().enumerate() {
        let const_name = ruby_const_name(&v.name);
        builder.line(&format!("{} = {}", const_name, idx));
    }
    builder.dedent();
    builder.line("end");

    // Generate one tiny FFI::Struct per variant payload (so the union can
    // reference a named layout). Variants without payload get a single dummy
    // byte so FFI accepts them.
    for v in &e.variants {
        let v_struct_name = format!("{}Variant{}", name, v.name);
        builder.line(&format!("class {} < FFI::Struct", v_struct_name));
        builder.indent();
        match &v.kind {
            EnumVariantKind::Unit => {
                builder.line("layout :_dummy, :uint8");
            }
            EnumVariantKind::Tuple(types) if !types.is_empty() => {
                builder.line("layout(");
                builder.indent();
                let last = types.len() - 1;
                for (i, (ty, ref_kind)) in types.iter().enumerate() {
                    let trailing = if i == last { "" } else { "," };
                    let ruby_ty = type_with_ref_to_ruby(ty, *ref_kind, config, ir, false);
                    let field_name = if types.len() == 1 {
                        "payload".to_string()
                    } else {
                        format!("payload_{}", i)
                    };
                    builder.line(&format!(":{}, {}{}", field_name, ruby_ty, trailing));
                }
                builder.dedent();
                builder.line(")");
            }
            EnumVariantKind::Tuple(_) => {
                builder.line("layout :_dummy, :uint8");
            }
            EnumVariantKind::Struct(fields) if !fields.is_empty() => {
                builder.line("layout(");
                builder.indent();
                let last = fields.len() - 1;
                for (i, f) in fields.iter().enumerate() {
                    let trailing = if i == last { "" } else { "," };
                    let ruby_ty = field_to_ruby_ffi_type(f, config, ir);
                    let field_name = ruby_field_name(&f.name);
                    builder.line(&format!(":{}, {}{}", field_name, ruby_ty, trailing));
                }
                builder.dedent();
                builder.line(")");
            }
            EnumVariantKind::Struct(_) => {
                builder.line("layout :_dummy, :uint8");
            }
        }
        builder.dedent();
        builder.line("end");
    }

    // Payload union: a member per variant
    builder.line(&format!("class {}", payload_name));
    builder.indent();
    builder.line("layout(");
    builder.indent();
    let last_idx = e.variants.len() - 1;
    for (i, v) in e.variants.iter().enumerate() {
        let trailing = if i == last_idx { "" } else { "," };
        let v_struct_name = format!("{}Variant{}", name, v.name);
        let field = ruby_field_name(&v.name);
        builder.line(&format!(":{}, {}{}", field, v_struct_name, trailing));
    }
    builder.dedent();
    builder.line(")");
    builder.dedent();
    builder.line("end");

    // Outer struct: tag + payload. The C ABI uses `#[repr(C, u8)]`
    // (1-byte tag); `:int` would shift every payload offset on
    // small-aligned variants — same family of bug Java/C#/Kotlin
    // fixed last week.
    builder.line(&format!("class {}", name));
    builder.indent();
    builder.line("layout(");
    builder.indent();
    builder.line(":tag, :uint8,");
    builder.line(&format!(":payload, {}", payload_name));
    builder.dedent();
    builder.line(")");

    // AzOption<T>.to_opt — Ruby nullable mirror with delete+clone
    // semantics (mirrors JVM commit 75a1fbcd2).
    //
    // Three extraction shapes:
    //   1. AzString payload → decode UTF-8 into a Ruby String, then call
    //      Native.az_option_<x>_delete to free the embedded AzString's Vec.ptr buffer.
    //   2. Wrapper-class payload → call Native.az_<payload>_clone to produce an independent struct,
    //      wrap in Azul::<Payload>, then delete the original Option (drops the original payload's
    //      heap allocations).
    //   3. Primitive payload → read the value (independent), delete the Option (no-op heap-wise but
    //      consistent).
    if e.variants.len() == 2 {
        let none = e.variants.iter().find(|v| v.name == "None");
        let some = e.variants.iter().find(|v| v.name == "Some");
        if let (Some(_), Some(sv)) = (none, some) {
            if let EnumVariantKind::Tuple(types) = &sv.kind {
                if types.len() == 1 {
                    let payload_ty = types[0].0.trim();
                    emit_ruby_to_opt_body(builder, &e.name, payload_ty, ir);
                }
            }
        }
    }

    // AzResult<T, E>.unwrap — return Ok payload or raise. Same three
    // shapes as to_opt; Err branch raises before any delete.
    if e.variants.len() == 2 {
        let ok = e.variants.iter().find(|v| v.name == "Ok");
        let err = e.variants.iter().find(|v| v.name == "Err");
        if let (Some(ov), Some(_)) = (ok, err) {
            match &ov.kind {
                EnumVariantKind::Tuple(types) if types.len() == 1 => {
                    let payload_ty = types[0].0.trim();
                    emit_ruby_unwrap_body(builder, &e.name, payload_ty, ir);
                }
                // `Result<(), E>`: the wrappers call `unwrap` on every Result they return.
                EnumVariantKind::Unit => emit_ruby_unwrap_void_body(builder, &e.name, ir),
                _ => {}
            }
        }
    }

    builder.dedent();
    builder.line("end");
}

// ============================================================================
// Callback typedef emission
// ============================================================================

fn emit_callback_typedef(
    builder: &mut CodeBuilder,
    cb: &CallbackTypedefDef,
    config: &CodegenConfig,
) {
    let name = ruby_symbol_for_callback(&config.apply_prefix(&cb.name));

    let mut parts: Vec<String> = Vec::with_capacity(cb.args.len());
    for arg in &cb.args {
        // Callbacks always pass non-trivially-sized things by pointer in Ruby's
        // FFI. We err on the side of `:pointer` for any non-primitive type.
        parts.push(arg_callback_ffi_type(&arg.type_name));
    }

    let ret = match &cb.return_type {
        Some(t) => arg_callback_ffi_type(t),
        None => ":void".to_string(),
    };

    builder.line(&format!(
        "callback :{}, [{}], {}",
        name,
        parts.join(", "),
        ret
    ));
}

/// Conservative FFI type for a callback argument: primitives map to their
/// natural FFI type, everything else falls back to `:pointer` because the C
/// ABI passes structs through stack/registers in ways `ffi` cannot mirror
/// without `.by_value` (which only works on already-attached FFI::Struct).
fn arg_callback_ffi_type(rust_type: &str) -> String {
    let trimmed = rust_type.trim();
    if trimmed.starts_with('*') || trimmed.starts_with('&') {
        return ":pointer".to_string();
    }
    if let Some(p) = primitive_to_ffi_symbol(trimmed) {
        return p.to_string();
    }
    ":pointer".to_string()
}

// ============================================================================
// Type translation: Rust IR → Ruby FFI symbol/class
// ============================================================================

/// Turn a `FieldDef` into the right Ruby FFI type token.
pub(crate) fn field_to_ruby_ffi_type(
    field: &FieldDef,
    config: &CodegenConfig,
    ir: &CodegenIR,
) -> String {
    type_with_ref_to_ruby(&field.type_name, field.ref_kind, config, ir, true)
}

/// Convert a (type_name, ref_kind) pair to a Ruby FFI type token.
///
/// `prefer_by_value` controls whether a non-primitive plain field becomes
/// `Foo.by_value` (true, structs) or stays as an FFI symbol (false).
pub(crate) fn type_with_ref_to_ruby(
    type_name: &str,
    ref_kind: FieldRefKind,
    config: &CodegenConfig,
    ir: &CodegenIR,
    prefer_by_value: bool,
) -> String {
    // Reference / pointer / boxed types: always `:pointer` on the Ruby side.
    match ref_kind {
        FieldRefKind::Ref
        | FieldRefKind::RefMut
        | FieldRefKind::Ptr
        | FieldRefKind::PtrMut
        | FieldRefKind::Boxed
        | FieldRefKind::OptionBoxed => return ":pointer".to_string(),
        FieldRefKind::Owned => {}
    }

    let trimmed = type_name.trim();

    // Array types: `[u8; 4]`
    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        if let Some(semi) = trimmed[1..trimmed.len() - 1].rfind(';') {
            let elem = trimmed[1..1 + semi].trim();
            let count = trimmed[1 + semi + 1..trimmed.len() - 1].trim();
            let elem_ffi = primitive_to_ffi_symbol(elem)
                .map(str::to_string)
                .unwrap_or_else(|| format!("{}.by_value", config.apply_prefix(elem)));
            return format!("[{}, {}]", elem_ffi, count);
        }
    }

    // Raw pointer literal in the type string ("*const u8" / "*mut Foo").
    if trimmed.starts_with('*') || trimmed.starts_with('&') {
        return ":pointer".to_string();
    }

    // Primitives.
    if let Some(p) = primitive_to_ffi_symbol(trimmed) {
        return p.to_string();
    }

    // Type aliases (e.g. `GLint = i32`, `GLuint = u32`). Resolve simple
    // aliases recursively to their target type. Aliases that carry a
    // `monomorphized_def` (CssPropertyValue<T> et al.) are emitted as
    // concrete `Az<Name>` types and we want to keep that name.
    if let Some(ta) = ir.find_type_alias(trimmed) {
        if ta.monomorphized_def.is_none() {
            return type_with_ref_to_ruby(&ta.target, ref_kind, config, ir, prefer_by_value);
        }
        // Monomorphized alias falls through to the struct/by_value path
        // below so it produces `Az<Name>.by_value`.
    }

    // Callback typedef: use the Ruby `callback :name` symbol.
    if ir.callback_typedefs.iter().any(|c| c.name == trimmed) {
        let sym = ruby_symbol_for_callback(&config.apply_prefix(trimmed));
        return format!(":{}", sym);
    }

    // Recursive struct/enum types can't be expanded inline (self-
    // referential definitions would loop). The C ABI stores them
    // behind a pointer; mirror that as `:pointer` on the Ruby side —
    // same strategy the C / C# generators use.
    if let Some(s) = ir.find_struct(trimmed) {
        if matches!(s.category, TypeCategory::Recursive) {
            return ":pointer".to_string();
        }
    }
    if let Some(e) = ir.find_enum(trimmed) {
        if matches!(e.category, TypeCategory::Recursive) {
            return ":pointer".to_string();
        }
    }

    // Unit (non-union) enum: stored as :int.
    if let Some(en) = ir.enums.iter().find(|e| e.name == trimmed) {
        if !en.is_union {
            return ":int".to_string();
        }
    }

    // Anything else is a struct / tagged union: pass by value.
    let prefixed = config.apply_prefix(trimmed);
    if prefer_by_value {
        format!("{}.by_value", prefixed)
    } else {
        format!("{}.by_value", prefixed)
    }
}

/// Map a Rust primitive type string to a Ruby FFI symbol.
fn primitive_to_ffi_symbol(rust_type: &str) -> Option<&'static str> {
    Some(match rust_type {
        "bool" => ":bool",
        "u8" => ":uint8",
        "i8" => ":int8",
        "u16" => ":uint16",
        "i16" => ":int16",
        "u32" => ":uint32",
        "i32" => ":int32",
        "u64" => ":uint64",
        "i64" => ":int64",
        "usize" => ":size_t",
        "isize" => ":ssize_t",
        "f32" => ":float",
        "f64" => ":double",
        "char" => ":char",
        "c_char" => ":char",
        "c_uchar" => ":uchar",
        "c_short" => ":short",
        "c_ushort" => ":ushort",
        "c_int" => ":int",
        "c_uint" => ":uint",
        "c_long" => ":long",
        "c_ulong" => ":ulong",
        "c_longlong" => ":long_long",
        "c_ulonglong" => ":ulong_long",
        "c_float" => ":float",
        "c_double" => ":double",
        "c_void" | "()" | "void" => ":void",
        _ => return None,
    })
}

// ============================================================================
// Identifier helpers
// ============================================================================

/// Ruby reserved words & FFI built-ins that collide with field names.
const RUBY_RESERVED: &[&str] = &[
    "alias", "and", "begin", "break", "case", "class", "def", "defined", "do", "else", "elsif",
    "end", "ensure", "false", "for", "if", "in", "module", "next", "nil", "not", "or", "redo",
    "rescue", "retry", "return", "self", "super", "then", "true", "undef", "unless", "until",
    "when", "while", "yield",
];

pub(crate) fn ruby_field_name(field: &str) -> String {
    if RUBY_RESERVED.contains(&field) {
        format!("{}_", field)
    } else {
        field.to_string()
    }
}

pub(crate) fn ruby_const_name(variant: &str) -> String {
    // Variant names from api.json are CamelCase (None, Some, RefreshDom).
    // Ruby constants must start with an uppercase letter, which matches.
    // Enforce that here.
    let mut chars = variant.chars();
    match chars.next() {
        Some(c) if c.is_ascii_uppercase() => variant.to_string(),
        Some(c) => format!("{}{}", c.to_ascii_uppercase(), chars.as_str()),
        None => "Unknown".to_string(),
    }
}

/// Convert a CamelCase callback name (e.g. "AzLayoutCallbackType") into the
/// Ruby symbol used in `callback :name, [...]` (e.g. "az_layout_callback_type").
pub(crate) fn ruby_symbol_for_callback(name: &str) -> String {
    snake_case(name)
}

/// Naive CamelCase → snake_case (sufficient for AzFooBar style identifiers).
/// True when the IR has an `Az<payload_ty>_clone` (DeepCopy) export.
fn ruby_has_clone(payload_ty: &str, ir: &CodegenIR) -> bool {
    use super::super::ir::FunctionKind;
    ir.functions
        .iter()
        .any(|f| f.class_name == payload_ty && matches!(f.kind, FunctionKind::DeepCopy))
}

/// True when the IR has an `Az<option_ty>_delete` export — needed
/// to free the outer Option/Result struct after payload extraction.
fn ruby_has_delete(option_ty: &str, ir: &CodegenIR) -> bool {
    use super::super::ir::FunctionKind;
    ir.functions
        .iter()
        .any(|f| f.class_name == option_ty && matches!(f.kind, FunctionKind::Delete))
}

/// True when the IR's struct for `payload_ty` is categorised as
/// String (TypeCategory::String) — same J.3 type-driven predicate
/// used by the JVM/CLR fix.
pub(super) fn ruby_payload_is_string(payload_ty: &str, ir: &CodegenIR) -> bool {
    use super::super::ir::TypeCategory;
    ir.find_struct(payload_ty)
        .map(|s| matches!(s.category, TypeCategory::String))
        .unwrap_or(false)
}

/// True when the IR has a wrapper class for `payload_ty` (struct
/// with `_delete`, not in an excluded category).
pub(super) fn ruby_payload_has_wrapper(payload_ty: &str, ir: &CodegenIR) -> bool {
    use super::super::ir::{FunctionKind, TypeCategory};
    let Some(s) = ir.find_struct(payload_ty) else {
        return false;
    };
    if matches!(
        s.category,
        TypeCategory::Recursive
            | TypeCategory::VecRef
            | TypeCategory::DestructorOrClone
            | TypeCategory::GenericTemplate
    ) {
        return false;
    }
    ir.functions
        .iter()
        .any(|f| f.class_name == payload_ty && matches!(f.kind, FunctionKind::Delete))
}

/// Emit the Ruby `def to_opt ... end` body for an `AzOption<T>` enum.
/// Three extraction shapes (AzString decode / wrapper clone / primitive).
fn emit_ruby_to_opt_body(
    builder: &mut CodeBuilder,
    option_name: &str,
    payload_ty: &str,
    ir: &CodegenIR,
) {
    let option_snake = snake_case(option_name);
    let delete_call = if ruby_has_delete(option_name, ir) {
        Some(format!("Native.az_{}_delete(self.to_ptr)", option_snake))
    } else {
        None
    };
    let emit_delete = |b: &mut CodeBuilder| {
        if let Some(ref del) = delete_call {
            b.line(del);
        }
    };

    builder.line("# Decode this Option as a Ruby nullable. The outer");
    builder.line("# Option is freed after payload extraction; wrapper");
    builder.line("# payloads are cloned so the returned object owns its");
    builder.line("# heap allocations independently.");
    builder.line("def to_opt");
    builder.indent();
    builder.line("if self[:tag] == 0");
    builder.indent();
    emit_delete(builder);
    builder.line("return nil");
    builder.dedent();
    builder.line("end");

    if ruby_payload_is_string(payload_ty, ir) {
        // AzString payload — read vec.ptr/.len, decode UTF-8, then
        // delete the Option (frees the Vec.ptr buffer).
        builder.line("__azs = self[:payload][:Some][:payload]");
        builder.line("__vp = __azs[:vec][:ptr]");
        builder.line("__vl = __azs[:vec][:len]");
        builder.line(
            "__out = (__vp.nil? || __vp.null? || __vl == 0) ? \"\" : \
             __vp.read_bytes(__vl.to_i).force_encoding(Encoding::UTF_8)",
        );
        emit_delete(builder);
        builder.line("__out");
    } else if ruby_has_clone(payload_ty, ir) && ruby_payload_has_wrapper(payload_ty, ir) {
        // Wrapper-class payload — clone first, wrap in the Azul::T
        // class, then delete the Option.
        let payload_snake = snake_case(payload_ty);
        let wrapper_class = format!("Azul::{}", payload_ty);
        builder.line(&format!(
            "__cloned = Native.az_{}_clone(self[:payload][:Some][:payload].to_ptr)",
            payload_snake
        ));
        emit_delete(builder);
        builder.line(&format!("{}.new(__cloned)", wrapper_class));
    } else {
        // Primitive or non-cloneable struct — pass-through then
        // delete. The returned value is captured into a local
        // before delete so any internal pointer fields aren't
        // freed under the caller (best-effort; non-cloneable
        // wrapper payloads are rare).
        builder.line("__val = self[:payload][:Some][:payload]");
        emit_delete(builder);
        builder.line("__val");
    }

    builder.dedent();
    builder.line("end");
}

/// Emit the Ruby `def unwrap ... end` body for an `AzResult<T, E>`
/// enum. Same three extraction shapes as [`emit_ruby_to_opt_body`];
/// Err branch raises before any delete.
fn emit_ruby_unwrap_body(
    builder: &mut CodeBuilder,
    result_name: &str,
    payload_ty: &str,
    ir: &CodegenIR,
) {
    let result_snake = snake_case(result_name);
    let delete_call = if ruby_has_delete(result_name, ir) {
        Some(format!("Native.az_{}_delete(self.to_ptr)", result_snake))
    } else {
        None
    };
    let emit_delete = |b: &mut CodeBuilder| {
        if let Some(ref del) = delete_call {
            b.line(del);
        }
    };

    builder.line("# Return the Ok payload, or raise RuntimeError on Err.");
    builder.line("# Wrapper payloads are cloned; primitives are passed");
    builder.line("# through; the outer Result is freed after extraction.");
    builder.line("def unwrap");
    builder.indent();
    builder.line("if self[:tag] != 0");
    builder.indent();
    // Err branch — raise before delete (so the user can read the Err
    // payload if they catch). Delete still runs on cleanup.
    builder.line(&format!(
        "raise \"{} unwrap on Err: #{{self[:payload][:Err][:payload].inspect}}\"",
        result_name
    ));
    builder.dedent();
    builder.line("end");

    if ruby_payload_is_string(payload_ty, ir) {
        builder.line("__azs = self[:payload][:Ok][:payload]");
        builder.line("__vp = __azs[:vec][:ptr]");
        builder.line("__vl = __azs[:vec][:len]");
        builder.line(
            "__out = (__vp.nil? || __vp.null? || __vl == 0) ? \"\" : \
             __vp.read_bytes(__vl.to_i).force_encoding(Encoding::UTF_8)",
        );
        emit_delete(builder);
        builder.line("__out");
    } else if ruby_has_clone(payload_ty, ir) && ruby_payload_has_wrapper(payload_ty, ir) {
        let payload_snake = snake_case(payload_ty);
        let wrapper_class = format!("Azul::{}", payload_ty);
        builder.line(&format!(
            "__cloned = Native.az_{}_clone(self[:payload][:Ok][:payload].to_ptr)",
            payload_snake
        ));
        emit_delete(builder);
        builder.line(&format!("{}.new(__cloned)", wrapper_class));
    } else {
        builder.line("__val = self[:payload][:Ok][:payload]");
        emit_delete(builder);
        builder.line("__val");
    }

    builder.dedent();
    builder.line("end");
    builder.line("# True when the tag is Ok.");
    builder.line("def ok?; self[:tag] == 0; end");
    builder.line("# True when the tag is Err.");
    builder.line("def err?; self[:tag] != 0; end");
}

/// The `unwrap` of an `AzResult<(), E>`: nil on Ok, a raise on Err. The wrappers of every
/// function that returns a Result call it, so a Result without a value needs it too.
fn emit_ruby_unwrap_void_body(builder: &mut CodeBuilder, result_name: &str, ir: &CodegenIR) {
    builder.line("# Return nil on Ok, or raise RuntimeError on Err.");
    builder.line("def unwrap");
    builder.indent();
    builder.line("if self[:tag] != 0");
    builder.indent();
    builder.line(&format!(
        "raise \"{} unwrap on Err: #{{self[:payload][:Err][:payload].inspect}}\"",
        result_name
    ));
    builder.dedent();
    builder.line("end");
    if ruby_has_delete(result_name, ir) {
        builder.line(&format!(
            "Native.az_{}_delete(self.to_ptr)",
            snake_case(result_name)
        ));
    }
    builder.line("nil");
    builder.dedent();
    builder.line("end");
    builder.line("# True when the tag is Ok.");
    builder.line("def ok?; self[:tag] == 0; end");
    builder.line("# True when the tag is Err.");
    builder.line("def err?; self[:tag] != 0; end");
}

/// Ruby-side identifier snake_case (class-name snake forms, callback
/// symbols). This is the shared `managed_host_invoker::to_snake_case`;
/// C-symbol → `attach_function` names go through
/// `functions::ruby_attach_name` instead (see its docs for why the two
/// must not be mixed).
pub(crate) use super::super::managed_host_invoker::to_snake_case as snake_case;
