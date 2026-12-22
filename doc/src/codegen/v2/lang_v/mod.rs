//! V (vlang) binding generator.
//!
//! Emits a single `azul.v` source file (`module azul`) that exposes the
//! C-ABI of `libazul` to V programs. This is the **archetype-A**
//! (C-ABI-direct) model, cloned from the Odin backend: V has no C-header
//! importer we rely on here, so — like Odin / Pascal / Nim — we translate
//! the whole FFI surface explicitly. Every struct becomes a plain V
//! `struct`, every enum a V `enum` with an explicit backing integer,
//! every tagged union a V `union` of per-variant structs (mirroring the
//! tested `lang_c` layout), every callback typedef a V `fn`-type alias,
//! and every exported symbol a top-level `fn C.AzFoo(...)` extern
//! declaration.
//!
//! # Names
//!
//! V refuses an uppercase letter in a field name, so an enum variant and a union field are
//! snake_case (`azul.AzUpdate.refresh_dom`, `AzTabIndex.override_in_parent`): [`snake_field`].
//! Types and functions keep the C names.
//!
//! # Why plain V structs (not `struct C.Foo`)
//!
//! V only *emits* a struct definition for structs it owns (`struct Foo`);
//! a `struct C.Foo` is assumed to come from a `#include`d header, which we
//! deliberately do not ship (this is the explicit-translation model). So
//! the records are declared as ordinary `pub struct AzFoo`, which V lays
//! out with C ABI (no field reordering, natural alignment). The extern
//! `fn C.AzFoo_bar(x AzFoo)` declarations reference those same records, so
//! passing them by value is ABI-identical to the C bindings — the linker
//! only matches the bare symbol name (`AzApp_create`, …).
//!
//! # Callbacks are C-direct (the key simplification)
//!
//! A top-level V `fn` compiles to a plain C function, so a V function
//! whose signature matches a callback typedef **is** a real C function
//! pointer. `on_click` / `layout` in the counter example are passed
//! straight to `C.AzButton_setOnClick` / `C.AzWindowCreateOptions_create`
//! — there is NO host-invoker table and NO handle registration, exactly
//! like the C / Zig / Odin / Nim bindings. For each callback typedef we
//! emit a V fn-type alias (`pub type AzButtonOnClickCallbackType =
//! fn (AzRefAny, AzCallbackInfo) AzUpdate`), and functions that take a
//! callback-wrapper arg bind the RAW C symbol taking that bare fn-pointer
//! typedef (matching the raw `_setOnClick` variant the DLL exports).
//!
//! # Order-independence
//!
//! V resolves module-scope declarations regardless of source order, so —
//! unlike C / Pascal — no forward declarations or topological sort are
//! needed. Types skipped for codegen (recursive / generic template) are
//! emitted as opaque pointer aliases (`pub type AzXmlNode = voidptr`) so
//! any by-pointer reference still resolves, mirroring the Odin backend.
//!
//! # Build / link requirements
//!
//! `#flag -L.` + `#flag -lazul` (plus the macOS `#flag darwin -framework
//! …` set) make V's C backend link `libazul`. The user drops
//! `libazul.{so,dylib}` / `azul.dll` on the library path and builds with
//! `v -no-skip-unused run .`. The generated `azul.v` is meant to live in an
//! `azul/` subdirectory imported via `import azul`.
//!
//! `-no-skip-unused` is needed: V writes a C prototype for every `fn C.` declaration (they carry
//! `@[c_extern]`, see `functions.rs`) but leaves out the types that only the functions the program
//! does not call name, and gcc stops at the first prototype ("unknown type name
//! `azul__AzIconDesignedFor`", V 0.5.2, run 45765384332); with the flag the C compiles and only
//! the link wants libazul (run 45766307680).

pub mod fields;
pub mod functions;
pub mod types;

#[cfg(test)]
#[path = "names_test.rs"]
mod names_test;

use std::collections::BTreeSet;

use anyhow::Result;

use super::{
    config::CodegenConfig,
    generator::CodeBuilder,
    ir::{ArgRefKind, CodegenIR, EnumDef, FieldRefKind, FunctionDef, StructDef, TypeCategory},
};

/// The C library name linked via `#flag -lazul`.
/// Resolves to `libazul.so` / `libazul.dylib` / `azul.dll` per platform.
pub const LIB_NAME: &str = "azul";

/// Generate the full `azul.v` source file.
pub fn generate(ir: &CodegenIR, config: &CodegenConfig) -> Result<String> {
    // V idiom is tab indentation.
    let mut b = CodeBuilder::new("\t");

    emit_header(&mut b);
    b.line("module azul");
    b.blank();
    emit_flags(&mut b);
    b.blank();

    // Track every emitted top-level name so a duplicate (a struct + a
    // type-alias sharing a name, a case-collision, …) can never produce a
    // V "redefinition" error.
    let mut emitted: BTreeSet<String> = BTreeSet::new();

    types::generate_types(&mut b, ir, config, &mut emitted);
    functions::generate_externs(&mut b, ir, config);
    fields::generate_string_helpers(&mut b, ir);
    fields::generate_field_accessors(&mut b, ir, config);

    Ok(b.finish())
}

fn emit_header(b: &mut CodeBuilder) {
    b.line("// ============================================================================");
    b.line("// azul.v — V (vlang) bindings for the Azul GUI framework");
    b.line("// Auto-generated by azul-doc codegen v2 (lang_v). DO NOT EDIT MANUALLY.");
    b.line("// ============================================================================");
    b.line("//");
    b.line("// The C-ABI surface is translated explicitly: structs -> struct, enums ->");
    b.line("// enum, tagged unions -> union, callback typedefs -> `fn`-type aliases, and");
    b.line("// every exported symbol is declared as a top-level `fn C.AzFoo(...)` extern.");
    b.line("// Symbol names match the C bindings verbatim (AzApp_create, ...); call them");
    b.line("// through the `C.` namespace (C.AzApp_create) and use the `azul.Az*` types.");
    b.line("// Enum variants and union fields are snake_case (azul.AzUpdate.refresh_dom):");
    b.line("// V refuses an uppercase letter in a field name.");
    b.line("//");
    b.line("// Callbacks are C-direct: a top-level V `fn` is a real C function pointer, so");
    b.line("// pass `on_click` / `layout` straight to C.AzButton_setOnClick /");
    b.line("// C.AzWindowCreateOptions_create — no host-invoker table, like the C / Zig");
    b.line("// / Odin / Nim bindings.");
    b.line("//");
    b.line("// Build: place libazul.{so,dylib}/azul.dll on the link path (`#flag -L.`)");
    b.line("// and build the directory with `v -no-skip-unused run .`: V leaves out the types");
    b.line("// of the functions a program does not call, but not their C prototypes.");
    b.line("// ============================================================================");
    b.blank();
}

/// Emit the `#flag` lines that tell V's C backend how to link `libazul`.
fn emit_flags(b: &mut CodeBuilder) {
    b.line("// Link against libazul. Drop libazul.{so,dylib}/azul.dll next to the program: the");
    b.line("// folder above this module (`@DIR/..`), whatever folder V starts the C compiler in,");
    b.line("// or the current one. macOS also needs the system frameworks WebRender / the");
    b.line("// windowing backend pull in.");
    b.line("#flag -L@DIR/..");
    b.line("#flag -L.");
    b.line(&format!("#flag -l{}", LIB_NAME));
    b.line(
        "#flag darwin -framework Foundation -framework AppKit -framework OpenGL -framework \
         CoreGraphics -framework CoreText",
    );
}

// ============================================================================
// Shared name / type helpers (used by submodules)
// ============================================================================

/// The `Az`-prefixed FFI type name for an IR type (e.g. `Dom` -> `AzDom`).
pub fn ffi_type_name(name: &str) -> String {
    format!("Az{}", name)
}

/// Is `name` a type declared somewhere in the IR (so it resolves to an
/// `Az`-prefixed V declaration)?
pub fn is_ir_type(name: &str, ir: &CodegenIR) -> bool {
    let n = name.trim();
    ir.find_struct(n).is_some()
        || ir.find_enum(n).is_some()
        || ir.find_type_alias(n).is_some()
        || ir.is_callback_typedef(n)
}

/// Map a Rust/IR value type to its V equivalent (by-value position).
///
/// Primitives map to V's native fixed-width types; `usize`/`isize` map to
/// V's pointer-sized `usize`/`isize` (== C `size_t`/`ssize_t`). C `int` /
/// `i32` map to V's 32-bit `int`. Pointers/references are delegated to
/// [`ptr_to_v`]. Anything the IR knows becomes `Az<Name>`; anything else
/// degrades to `voidptr`.
pub fn map_type_to_v(rust_type: &str, ir: &CodegenIR) -> String {
    let t = rust_type.trim();

    if let Some(rest) = t.strip_prefix("*const ") {
        return ptr_to_v(rest, ir);
    }
    if let Some(rest) = t.strip_prefix("*mut ") {
        return ptr_to_v(rest, ir);
    }
    if let Some(rest) = t.strip_prefix("&mut ") {
        return ptr_to_v(rest, ir);
    }
    if let Some(rest) = t.strip_prefix('&') {
        return ptr_to_v(rest, ir);
    }

    // Arrays: `[T; N]` -> `[N]<VT>`
    if t.starts_with('[') && t.ends_with(']') {
        let inner = &t[1..t.len() - 1];
        if let Some(semi) = inner.rfind(';') {
            let elem = inner[..semi].trim();
            if let Ok(n) = inner[semi + 1..].trim().parse::<usize>() {
                return format!("[{}]{}", n, map_type_to_v(elem, ir));
            }
        }
    }

    match t {
        // Void in value position never really occurs (void returns are
        // handled by omitting the return type); degrade to an opaque ptr.
        "void" | "c_void" | "()" => "voidptr".to_string(),

        "bool" | "GLboolean" => "bool".to_string(),

        "u8" | "c_uchar" => "u8".to_string(),
        "i8" | "c_char" => "i8".to_string(),
        "u16" | "c_ushort" => "u16".to_string(),
        "i16" | "c_short" => "i16".to_string(),
        "u32" | "c_uint" | "GLuint" | "GLenum" | "GLbitfield" => "u32".to_string(),
        // Not `int`: that is 64 bits wide on a 64-bit system since V 0.5.3.
        "i32" | "c_int" | "GLint" | "GLsizei" => "i32".to_string(),
        // C `long`/`unsigned long` are 8 bytes on the LP64 targets azul
        // ships (Linux/macOS) and 4 on Windows LLP64; azul's public
        // surface does not use them, so mapping to 64-bit is safe here.
        "u64" | "c_ulong" | "c_ulonglong" | "GLuint64" => "u64".to_string(),
        "i64" | "c_long" | "c_longlong" | "GLint64" => "i64".to_string(),
        "f32" | "c_float" | "GLfloat" | "GLclampf" => "f32".to_string(),
        "f64" | "c_double" | "GLdouble" | "GLclampd" => "f64".to_string(),
        // Pointer-sized integers: V `usize`/`isize` == C size_t/ssize_t.
        "usize" | "size_t" | "uintptr_t" => "usize".to_string(),
        "isize" | "ssize_t" | "intptr_t" | "GLsizeiptr" | "GLintptr" => "isize".to_string(),

        _ => {
            if is_ir_type(t, ir) {
                ffi_type_name(t)
            } else {
                "voidptr".to_string()
            }
        }
    }
}

/// Map the pointee of a pointer/reference to a V pointer expression.
///
/// - `void`/`c_void` -> `voidptr`
/// - a known IR type -> `&Az<Name>`
/// - a primitive -> `&<VT>`
/// - anything else -> `voidptr`
pub fn ptr_to_v(inner: &str, ir: &CodegenIR) -> String {
    let inner = inner.trim();
    match inner {
        "c_void" | "void" | "()" => "voidptr".to_string(),
        _ => {
            if is_ir_type(inner, ir) {
                format!("&{}", ffi_type_name(inner))
            } else {
                let mapped = map_type_to_v(inner, ir);
                if mapped == "voidptr" {
                    "voidptr".to_string()
                } else {
                    format!("&{}", mapped)
                }
            }
        }
    }
}

/// Map a `(type_name, FieldRefKind)` pair to the V field/param type.
pub fn field_type_for_ref_kind(type_name: &str, ref_kind: &FieldRefKind, ir: &CodegenIR) -> String {
    match ref_kind {
        FieldRefKind::Owned => map_type_to_v(type_name, ir),
        FieldRefKind::Ref
        | FieldRefKind::RefMut
        | FieldRefKind::Ptr
        | FieldRefKind::PtrMut
        | FieldRefKind::Boxed
        | FieldRefKind::OptionBoxed => ptr_to_v(type_name, ir),
    }
}

/// Map a `(type_name, ArgRefKind)` pair to the V argument type.
pub fn arg_type_for_ref_kind(type_name: &str, ref_kind: &ArgRefKind, ir: &CodegenIR) -> String {
    match ref_kind {
        ArgRefKind::Owned => map_type_to_v(type_name, ir),
        ArgRefKind::Ref | ArgRefKind::RefMut | ArgRefKind::Ptr | ArgRefKind::PtrMut => {
            ptr_to_v(type_name, ir)
        }
    }
}

/// The spelling of an enum variant or a union field in V: snake_case. V refuses an uppercase letter
/// in a field name ("field name `LineStart` cannot contain uppercase letters, use snake_case
/// instead", V 0.5.2: every enum variant and every union field of `azul.v` was an error), so
/// `RefreshDomAllWindows` is `refresh_dom_all_windows`, `KeyA` is `key_a` and `UTF8Mode` is
/// `utf8_mode`; a word V reserves gets its trailing underscore (`Type` is `type_`).
pub fn snake_field(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() {
            let prev = i.checked_sub(1).map(|j| chars[j]);
            let next = chars.get(i + 1).copied();
            // A word starts at an uppercase letter after a lowercase letter or a digit, and at the
            // last capital of an acronym when a lowercase letter follows it (`HTTPRequest`).
            let word_start = match prev {
                Some(p) if p.is_ascii_lowercase() || p.is_ascii_digit() => true,
                Some(p) if p.is_ascii_uppercase() => next.is_some_and(|n| n.is_ascii_lowercase()),
                _ => false,
            };
            if word_start {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    sanitize_identifier(&out)
}

/// [`snake_field`] of each name of one enum or union, kept apart: two names that fold to the same
/// word get a trailing underscore on the later one.
pub fn snake_fields<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    names
        .into_iter()
        .map(|n| {
            let mut field = snake_field(n);
            while !seen.insert(field.clone()) {
                field.push('_');
            }
            field
        })
        .collect()
}

/// The name of a struct field in V. V refuses a field name that starts with an underscore ("field
/// name `_reserved` cannot start with `_`", V 0.5.2: 27 members of `azul.v` - `_reserved`,
/// `_abi_mut`, `_abi_ref` and the fields of tuple structs, `_0`, `_1`, `_2`), so the underscores
/// move to the end (`reserved_`, `abi_mut_`) and a name that would then start with a digit gets an
/// `f` (`f0`, `f1`). Layout is by position, the names are the binding's own.
pub fn v_field_name(name: &str) -> String {
    let rest = name.trim_start_matches('_');
    if rest.len() == name.len() {
        return sanitize_identifier(name);
    }
    match rest.chars().next() {
        None => "unnamed".to_string(),
        Some(c) if c.is_ascii_digit() => format!("f{rest}"),
        Some(_) => format!("{rest}_"),
    }
}

/// Sanitize a name for use as a V identifier. V reserved words get a
/// trailing underscore (V is case-sensitive, so only exact keyword matches
/// collide).
pub fn sanitize_identifier(name: &str) -> String {
    if is_v_keyword(name) {
        format!("{}_", name)
    } else {
        name.to_string()
    }
}

fn is_v_keyword(s: &str) -> bool {
    matches!(
        s,
        "as" | "asm"
            | "assert"
            | "atomic"
            | "break"
            | "const"
            | "continue"
            | "defer"
            | "else"
            | "enum"
            | "false"
            | "fn"
            | "for"
            | "go"
            | "goto"
            | "if"
            | "import"
            | "in"
            | "interface"
            | "is"
            | "isreftype"
            | "lock"
            | "match"
            | "module"
            | "mut"
            | "none"
            | "or"
            | "pub"
            | "return"
            | "rlock"
            | "select"
            | "shared"
            | "sizeof"
            | "spawn"
            | "static"
            | "struct"
            | "true"
            | "type"
            | "typeof"
            | "union"
            | "unsafe"
            | "volatile"
            | "__global"
            | "__offsetof"
    )
}

// ============================================================================
// Shared inclusion filters (mirror the Odin / Pascal backend's rules)
// ============================================================================

/// A struct gets a real V `struct`; skipped ones become opaque pointer
/// aliases. Only Recursive / GenericTemplate are skipped — VecRef /
/// DestructorOrClone are kept because Vec wrappers embed them as fields
/// and eliding them would corrupt surrounding field offsets.
pub fn include_struct(s: &StructDef, config: &CodegenConfig) -> bool {
    if !config.should_include_type(&s.name) {
        return false;
    }
    if !s.generic_params.is_empty() {
        return false;
    }
    !matches!(
        s.category,
        TypeCategory::Recursive | TypeCategory::GenericTemplate
    )
}

pub fn include_enum(e: &EnumDef, config: &CodegenConfig) -> bool {
    if !config.should_include_type(&e.name) {
        return false;
    }
    if !e.generic_params.is_empty() {
        return false;
    }
    !matches!(
        e.category,
        TypeCategory::Recursive | TypeCategory::GenericTemplate
    )
}

/// Whether a function should get an extern declaration. Mirrors the Odin /
/// Pascal filter: skip functions whose owning class is a recursive /
/// VecRef / destructor / generic-template type.
pub fn should_emit_function(func: &FunctionDef, ir: &CodegenIR, config: &CodegenConfig) -> bool {
    // A trait entry point an api.json `derive` declares is not what the
    // `DestructorOrClone` exclusion below is for. That category is excluded
    // because those types' ordinary methods traffic in callback function
    // pointers this binding cannot marshal; `Az{T}_toDbgString(ptr) ->
    // AzString` traffics in neither, and is the same shape as the ~2800
    // `_toDbgString` declarations this binding already emits. Excluding it
    // wholesale is why every `*VecDestructor` declared `Debug` and named it
    // nowhere. (`*VecDestructor` is a tagged union, hence `find_enum`.)
    // RECURSIVE types are here for the same reason. `XmlNodeChild` and friends
    // are excluded below because their ORDINARY methods traffic in a shape
    // this binding cannot express by value - but `Az{T}_partialEq(a, b) ->
    // bool` and `Az{T}_toDbgString(ptr) -> AzString` take a pointer and return
    // a scalar, so the exclusion never applied to them. That is why the same
    // four types - `Xml`, `XmlNodeChild`, `XmlNodeChildVec`,
    // `ResultXmlXmlError` - showed up as the residue in fourteen bindings at
    // once: one cause, not fourteen.
    if func.kind.is_declared_capability()
        && (ir.find_enum(&func.class_name).is_some_and(|e| {
            matches!(
                e.category,
                TypeCategory::DestructorOrClone | TypeCategory::Recursive
            )
        }) || ir
            .find_struct(&func.class_name)
            .is_some_and(|s| s.category == TypeCategory::Recursive))
    {
        return config.should_include_type(&func.class_name);
    }

    if !config.should_include_type(&func.class_name) {
        return false;
    }
    if let Some(s) = ir.find_struct(&func.class_name) {
        if matches!(
            s.category,
            TypeCategory::Recursive
                | TypeCategory::VecRef
                | TypeCategory::DestructorOrClone
                | TypeCategory::GenericTemplate
        ) {
            return false;
        }
        if !s.generic_params.is_empty() {
            return false;
        }
    }
    if let Some(e) = ir.find_enum(&func.class_name) {
        if matches!(
            e.category,
            TypeCategory::Recursive
                | TypeCategory::DestructorOrClone
                | TypeCategory::GenericTemplate
        ) {
            return false;
        }
        if !e.generic_params.is_empty() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod field_access_tests {
    use std::sync::OnceLock;

    use super::{super::config::CodegenConfig, generate};

    fn out() -> &'static str {
        static OUT: OnceLock<String> = OnceLock::new();
        OUT.get_or_init(|| {
            generate(super::super::bug_classes::ir(), &CodegenConfig::c_header())
                .expect("v codegen")
        })
    }

    /// The generated fn whose first line starts with `prefix`, up to its
    /// closing brace.
    fn fn_text(prefix: &str) -> String {
        let start = out()
            .lines()
            .position(|l| l.starts_with(prefix))
            .unwrap_or_else(|| panic!("no line starts with `{}`", prefix));
        out()
            .lines()
            .skip(start)
            .take_while(|l| *l != "}")
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_window_title_is_read_without_consuming_it() {
        let p = fn_text("pub fn (self &AzFullWindowState) get_title() string");
        assert!(p.contains("az_string_to_v(&self.title)"), "{}", p);
        assert!(!p.contains("_delete"), "{}", p);
    }

    #[test]
    fn setting_the_window_title_releases_the_old_string_then_stores_a_fresh_one() {
        let p = fn_text("pub fn (mut self AzFullWindowState) set_title(v string)");
        let fresh = p.find("az_str(v)").expect(&p);
        let del = p.find("C.AzString_delete(&self.title)").expect(&p);
        assert!(fresh < del, "{}", p);
        assert!(p.contains("self.title = fresh"), "{}", p);
    }

    #[test]
    fn the_window_state_getter_returns_a_deep_copy() {
        let p = fn_text("pub fn (self &AzWindowCreateOptions) get_window_state() AzFullWindowState");
        assert!(p.contains("C.AzFullWindowState_clone(&self.window_state)"), "{}", p);
    }

    #[test]
    fn setting_the_window_state_releases_the_old_one_then_takes_the_new_one() {
        let p = fn_text(
            "pub fn (mut self AzWindowCreateOptions) set_window_state(v AzFullWindowState)",
        );
        let del = p.find("C.AzFullWindowState_delete(&self.window_state)").expect(&p);
        let mv = p.find("self.window_state = v").expect(&p);
        assert!(del < mv, "{}", p);
    }

    #[test]
    fn the_text_input_text_is_settable_although_get_text_exists() {
        let p = fn_text("pub fn (mut self AzTextInputState) set_text(v AzU32Vec)");
        assert!(p.contains("C.AzU32Vec_delete(&self.text)"), "{}", p);
    }

    #[test]
    fn an_azstring_converts_to_a_v_string_by_copying() {
        let p = fn_text("pub fn az_string_to_v(s &AzString) string");
        assert!(p.contains(".clone()"), "{}", p);
    }
}
