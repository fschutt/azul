//! Common utilities for C++ code generation
//!
//! This module provides shared helper functions used by all C++ dialect generators.

use super::super::{config::*, ir::*};

// ============================================================================
// C++ Reserved Keywords
// ============================================================================

/// C++ reserved keywords that need to be escaped by appending underscore
pub const CPP_RESERVED_KEYWORDS: &[&str] = &[
    // gcc/clang predefine `linux`/`unix` as macros on those platforms — escape so
    // a field named `linux` doesn't expand to `1` (kept in sync with lang_c).
    "linux",
    "unix",
    // windows.h (which Windows apps include next to azul.h) #defines these object-like
    // macros, so an arg named e.g. `near` expands to nothing -> "expected
    // expression" (hit by GlContextPtr::depth_range(double near, double far)).
    // Escape them so the generated C++ params don't collide.
    "near",
    "far",
    "small",
    "min",
    "max",
    "alignas",
    "alignof",
    "and",
    "and_eq",
    "asm",
    "auto",
    "bitand",
    "bitor",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "char8_t",
    "char16_t",
    "char32_t",
    "class",
    "compl",
    "concept",
    "const",
    "consteval",
    "constexpr",
    "constinit",
    "const_cast",
    "continue",
    "co_await",
    "co_return",
    "co_yield",
    "decltype",
    "default",
    "delete",
    "do",
    "double",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "false",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "not",
    "not_eq",
    "nullptr",
    "operator",
    "or",
    "or_eq",
    "private",
    "protected",
    "public",
    "reflexpr",
    "register",
    "reinterpret_cast",
    "requires",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "synchronized",
    "template",
    "this",
    "thread_local",
    "throw",
    "true",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "wchar_t",
    "while",
    "xor",
    "xor_eq",
];

/// Escape C++ reserved keywords by appending an underscore
pub fn escape_cpp_keyword(name: &str) -> String {
    if CPP_RESERVED_KEYWORDS.contains(&name) {
        format!("{}_", name)
    } else {
        name.to_string()
    }
}

/// Escape method name (handles new, default which are reserved)
pub fn escape_method_name(name: &str) -> String {
    match name {
        "new" => "new_".to_string(),
        "default" => "default_".to_string(),
        _ => escape_cpp_keyword(name),
    }
}

/// `MouseUp` / `mouseUp` / `smallButton` -> `mouse_up` / `small_button`, with
/// acronym runs kept together (`RGBValue` -> `rgb_value`, `translateX` ->
/// `translate_x`). The IR spells enum-variant constructors in lowerCamelCase
/// (`AzEventFilter_hover`, `AzRibbonItem_smallButton`) while every other
/// method the C++ wrapper emits is snake_case from api.json; the variant
/// constructors have to follow the wrapper's convention, not the C symbol's.
pub fn variant_to_snake(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() {
            let prev_lower =
                i > 0 && (chars[i - 1].is_ascii_lowercase() || chars[i - 1].is_ascii_digit());
            let acronym_end = i > 0
                && chars[i - 1].is_ascii_uppercase()
                && chars
                    .get(i + 1)
                    .map(|n| n.is_ascii_lowercase())
                    .unwrap_or(false);
            if prev_lower || acronym_end {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `copy_from_ptr(ptr: *const T, len: usize)` and friends take a pointer to
/// `len` CONTIGUOUS C values, not a borrow of one wrapper object. The generic
/// `*const T -> const Wrapper&` mapping is wrong for them: the wrapper class
/// has an ownership flag after `inner_`, so an array of wrappers is not an
/// array of C structs, and a caller cannot even form a `const Wrapper&` that
/// refers into a C array. Such arguments keep the raw C pointer type.
pub fn is_array_ptr_arg(arg: &FunctionArg, args: &[FunctionArg]) -> bool {
    arg.name == "ptr"
        && matches!(arg.ref_kind, ArgRefKind::Ptr)
        && args.iter().any(|a| a.name == "len")
}

// ============================================================================
// Function Classification Helpers
// ============================================================================

/// Check if a function is a constructor (including Default trait)
pub fn is_constructor_or_default(func: &FunctionDef) -> bool {
    matches!(func.kind, FunctionKind::Constructor) || func.kind.is_default_constructor()
}

/// Is `func` one of a wrapper class's instance methods: anything but a
/// constructor, the Default constructor, or `_delete`. The destructor owns
/// the `_delete` call; a public `delete_()` next to it freed the value a
/// second time when the object went out of scope.
pub fn is_wrapper_method(func: &FunctionDef) -> bool {
    !is_constructor_or_default(func) && func.kind != FunctionKind::Delete
}

/// Check if callback substitution should be applied for a function
/// True for any "user-facing" function (constructors, instance methods both
/// const and mut, static methods); skipped for trait-generated functions and
/// enum-variant constructors.
pub fn should_substitute_callbacks(func: &FunctionDef) -> bool {
    matches!(
        func.kind,
        FunctionKind::Constructor
            | FunctionKind::Method
            | FunctionKind::MethodMut
            | FunctionKind::StaticMethod
    ) || func.kind.is_default_constructor()
}

// ============================================================================
// Primitive Type Handling
// ============================================================================

/// Check if a type name is a primitive type
pub fn is_primitive(type_name: &str) -> bool {
    matches!(
        type_name,
        "bool" | "u8" | "u16" | "u32" | "u64" | "usize" |
        "i8" | "i16" | "i32" | "i64" | "isize" |
        "f32" | "f64" | "c_void" | "()" |
        // C FFI types
        "c_int" | "c_uint" | "c_long" | "c_ulong" |
        "c_char" | "c_uchar" | "c_short" | "c_ushort" |
        "c_longlong" | "c_ulonglong" | "c_float" | "c_double"
    )
}

/// Convert Rust primitive type to C type
pub fn primitive_to_c(type_name: &str) -> String {
    match type_name {
        "bool" => "bool".to_string(),
        "u8" => "uint8_t".to_string(),
        "u16" => "uint16_t".to_string(),
        "u32" => "uint32_t".to_string(),
        "u64" => "uint64_t".to_string(),
        "usize" => "size_t".to_string(),
        "i8" => "int8_t".to_string(),
        "i16" => "int16_t".to_string(),
        "i32" => "int32_t".to_string(),
        "i64" => "int64_t".to_string(),
        "isize" => "ptrdiff_t".to_string(),
        "f32" => "float".to_string(),
        "f64" => "double".to_string(),
        "c_void" | "()" => "void".to_string(),
        // C FFI types
        "c_char" => "char".to_string(),
        "c_uchar" => "unsigned char".to_string(),
        "c_short" => "short".to_string(),
        "c_ushort" => "unsigned short".to_string(),
        "c_int" => "int".to_string(),
        "c_uint" => "unsigned int".to_string(),
        "c_long" => "long".to_string(),
        "c_ulong" => "unsigned long".to_string(),
        "c_longlong" => "long long".to_string(),
        "c_ulonglong" => "unsigned long long".to_string(),
        "c_float" => "float".to_string(),
        "c_double" => "double".to_string(),
        _ => type_name.to_string(),
    }
}

// ============================================================================
// api.json constants
// ============================================================================

/// The api.json constants a class declares, as in-class static members:
/// `GlContextPtr::ACCUM_ALPHA_BITS`, the same spelling Rust uses.
///
/// WHY IN-CLASS, AND NOT AT NAMESPACE SCOPE
/// ----------------------------------------
/// azul.h - which every one of these headers includes - already defines the
/// PREFIXED spelling as an object-like macro
/// (`#define AzGlContextPtr_ACCUM_ALPHA_BITS 0x0D5B`), so a namespace-scope
/// `const uint32_t AzGlContextPtr_ACCUM_ALPHA_BITS = ...;` would be
/// macro-expanded into `const uint32_t 0x0D5B = 0x0D5B;` and fail to parse.
/// The UNPREFIXED spelling has to live somewhere that is not `namespace azul`
/// either: the examples all say `using namespace azul;`, and dropping 1400
/// short, shouty names into the global scope is how a binding collides with
/// everything a program already has. A class scope is neither: the names are
/// reachable only through `GlContextPtr::`.
///
/// `static const` (C++03) / `static constexpr` (C++11+) with an in-class
/// initializer is legal for an integral type in every dialect. No out-of-line
/// definition is emitted: reading one of these in a value context is not an
/// odr-use, and nothing in the generated code takes their address.
///
/// A class that declares constants but gets NO class body (a skipped category,
/// or an empty Copy struct that renders as a typedef) would lose them; today
/// every constant in api.json belongs to a class that has a body, and
/// `every_constant_reaches_every_binding` is the test that notices if that
/// ever stops being true.
pub fn generate_class_constants(
    struct_def: &StructDef,
    ir: &CodegenIR,
    standard: CppStandard,
) -> String {
    let prefix = format!("{}_", struct_def.name);
    let consts: Vec<&ConstantDef> = ir
        .constants
        .iter()
        .filter(|c| c.name.starts_with(&prefix))
        .collect();
    if consts.is_empty() {
        return String::new();
    }

    let member_kw = if standard.has_constexpr() {
        "static constexpr"
    } else {
        "static const"
    };
    let mut code = String::new();
    code.push_str("\r\n");
    // Explicit, so the block does not depend on which access section the
    // class body happens to end in.
    code.push_str("public:\r\n");
    code.push_str("    // api.json constants, spelled `AZ_<NAME>`: these are the OpenGL enum\r\n");
    code.push_str(
        "    // values, and both the bare name and the `GL_` one are object-like macros\r\n",
    );
    code.push_str(
        "    // in headers a caller may have included first (`TRUE`/`FALSE`/`NO_ERROR`/\r\n",
    );
    code.push_str(
        "    // `RGB` in <windows.h>, every `GL_*` in <GL/gl.h>). A macro ignores scope,\r\n",
    );
    code.push_str(
        "    // so either would rewrite the member's name and break this header; `AZ_` is\r\n",
    );
    code.push_str(
        "    // defined by nothing. AZUL_NO_CLASS_CONSTANTS skips the block regardless.\r\n",
    );
    code.push_str("#ifndef AZUL_NO_CLASS_CONSTANTS\r\n");
    for constant in consts {
        let name = constant.member_name();
        // A 64-bit literal needs the suffix to have a 64-bit type in the
        // dialects where `long` is 32 bits (LLP64); the narrower ones fit an
        // `int`/`unsigned int` and need none.
        let suffix = match constant.type_name.as_str() {
            "u64" | "usize" => "ULL",
            "i64" | "isize" => "LL",
            _ => "",
        };
        code.push_str(&format!(
            "    {} {} {} = {}{};\r\n",
            member_kw,
            primitive_to_c(&constant.type_name),
            name,
            constant.value,
            suffix
        ));
    }
    code.push_str("#endif // AZUL_NO_CLASS_CONSTANTS\r\n");
    code
}

// ============================================================================
// Type Classification
// ============================================================================

/// Check if a struct is a Vec type (has ptr, len, cap, destructor fields)
pub fn is_vec_type(struct_def: &StructDef) -> bool {
    matches!(struct_def.category, TypeCategory::Vec)
}

/// Does the struct have the C Vec layout - `ptr`, `len`, `cap`, `destructor`?
/// Broader than [`is_vec_type`]: the `Vec` category is assigned from an
/// api.json `vec_element_type` marker that only some Vecs carry (`U8Vec`,
/// `StringVec`), while `DomVec` or `RibbonTabVec` are categorized `Regular`
/// yet are Vecs all the same - every `*Vec` class the C API exposes a
/// `copyFromPtr` for has exactly these four fields (plus the `flags` byte,
/// see `ir::is_vec_field_count`).
pub fn has_vec_layout(struct_def: &StructDef) -> bool {
    let has = |n: &str| struct_def.fields.iter().any(|f| f.name == n);
    crate::codegen::v2::ir::is_vec_field_count(struct_def.fields.iter().map(|f| f.name.as_str()))
        && has("ptr")
        && has("len")
        && has("cap")
        && has("destructor")
}

/// Check if a struct is a String type
pub fn is_string_type(struct_def: &StructDef) -> bool {
    matches!(struct_def.category, TypeCategory::String)
}

/// Check if a struct is an Option type
pub fn is_option_type(struct_def: &StructDef) -> bool {
    matches!(struct_def.category, TypeCategory::Option)
}

/// Check if a struct is a Result type
pub fn is_result_type(struct_def: &StructDef) -> bool {
    matches!(struct_def.category, TypeCategory::Result)
}

/// Check if an enum is an Option type
pub fn is_option_enum(enum_def: &EnumDef) -> bool {
    matches!(enum_def.category, TypeCategory::Option)
}

/// Check if an enum is a Result type
pub fn is_result_enum(enum_def: &EnumDef) -> bool {
    matches!(enum_def.category, TypeCategory::Result)
}

/// For an `OptionXxx` enum, return the inner type carried by the `Some`
/// variant. Returns `None` if the enum is not an Option or has no payload.
pub fn get_option_inner_from_enum(enum_def: &EnumDef) -> Option<String> {
    if !is_option_enum(enum_def) {
        return None;
    }
    let some = enum_def.variants.iter().find(|v| v.name == "Some")?;
    if let EnumVariantKind::Tuple(payload) = &some.kind {
        payload.first().map(|(t, _)| t.clone())
    } else {
        None
    }
}

/// For a `ResultXxx` enum, return the (Ok, Err) payload types.
/// Returns `None` if the enum is not a Result or is missing Ok/Err.
pub fn get_result_payload_types(enum_def: &EnumDef) -> Option<(String, String)> {
    if !is_result_enum(enum_def) {
        return None;
    }
    let ok = enum_def.variants.iter().find(|v| v.name == "Ok")?;
    let err = enum_def.variants.iter().find(|v| v.name == "Err")?;
    let ok_t = if let EnumVariantKind::Tuple(p) = &ok.kind {
        p.first().map(|(t, _)| t.clone())?
    } else {
        return None;
    };
    let err_t = if let EnumVariantKind::Tuple(p) = &err.kind {
        p.first().map(|(t, _)| t.clone())?
    } else {
        return None;
    };
    Some((ok_t, err_t))
}

/// Emit non-prefixed value constants for a unit (non-union) enum, scoped in
/// a namespace so user code can write `Update::RefreshDom` (the same spelling
/// Rust uses) while every constant keeps the raw C enum type (`AzUpdate`) and
/// therefore stays implicitly usable wherever the C API expects the enum —
/// including as the return value of a raw fn-ptr callback.
///
/// This intentionally replaces the old `using Update = AzUpdate;` type alias:
/// a namespace and a type cannot share a name in the same scope, and the
/// constants are the part user code actually spells. The C type name
/// (`AzUpdate`) remains available for signatures, and every existing
/// `AzUpdate_RefreshDom` constant spelling keeps working.
///
/// The api.json functions the enum declares itself ([`enum_holder_functions`])
/// join the constants in the same namespace, so `LayoutFlexDirection::
/// get_axis(dir)` and `MapTheme::stylesheet(theme, window_theme)` are
/// reachable the way a struct's methods are.
///
/// `const_decl` is the per-standard variable form:
///   - C++03:    "static const"      (internal linkage, constant-initialized)
///   - C++11/14: "constexpr"         (internal linkage per TU — header-safe)
///   - C++17+:   "inline constexpr"  (one entity across TUs)
pub fn generate_enum_constants_namespace(
    enum_def: &EnumDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    const_decl: &str,
    standard: CppStandard,
) -> String {
    let enum_name = &enum_def.name;
    let c_type_name = config.apply_prefix(enum_name);
    let mut code = String::new();
    // Suppressed when this header is #included as the global-module fragment
    // of azul.cppm (which #defines AZUL_MODULE_EXPORT): the module re-declares
    // these constants in its own exported purview so `import azul;` consumers
    // see `azul::Update::RefreshDom`. A module-attached re-declaration would
    // collide with a global-fragment one, hence the guard.
    code.push_str("#ifndef AZUL_MODULE_EXPORT\r\n");
    code.push_str(&format!("namespace {} {{\r\n", enum_name));
    for variant in &enum_def.variants {
        code.push_str(&format!(
            "    {} {} {} = {}_{};\r\n",
            const_decl, c_type_name, variant.name, c_type_name, variant.name
        ));
    }
    for (name, func) in enum_holder_functions(enum_def, ir) {
        let (sig, body) =
            enum_holder_function_signature(&name, func, enum_def, ir, config, standard);
        code.push_str(&format!("    inline {} {}\r\n", sig, body));
    }
    code.push_str(&format!("}} // namespace {}\r\n", enum_name));
    code.push_str("#endif // AZUL_MODULE_EXPORT\r\n\r\n");
    code
}

/// ODR-safe variant of [`generate_enum_constants_namespace`] for the
/// pre-C++17 dialects (C++03/11/14), where namespace-scope `const` /
/// `constexpr` constants have INTERNAL linkage — each translation unit gets
/// its own copy, so `&Update::RefreshDom` differs between TUs and taking that
/// address inside a cross-TU `inline` function is an ODR violation.
///
/// The fix is the standard header-only external-linkage-constant idiom: a
/// class *template*'s static data members have external linkage and the
/// linker merges them to a single definition across TUs (templates are exempt
/// from the one-definition rule for their own definitions). `Update` becomes a
/// typedef/alias to that template instance, so `Update::RefreshDom` still
/// reads as an `AzUpdate` value *and* has one address program-wide.
///
/// C++17+ keeps the cleaner `inline constexpr` namespace form (inline
/// variables already have external linkage) — see the caller split.
///
/// C++03 picks `static const` + `typedef` (no `constexpr`/`using` there) vs
/// `static constexpr` + `using` for C++11/14.
pub fn generate_enum_constants_extern(
    enum_def: &EnumDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) -> String {
    let is_cpp03 = standard == CppStandard::Cpp03;
    let enum_name = &enum_def.name;
    let c_type_name = config.apply_prefix(enum_name);
    let member_kw = if is_cpp03 {
        "static const"
    } else {
        "static constexpr"
    };
    let def_kw = if is_cpp03 { "const" } else { "constexpr" };
    let holder = format!("{}_consts_", enum_name);

    let mut code = String::new();
    // See generate_enum_constants_namespace for the AZUL_MODULE_EXPORT guard.
    code.push_str("#ifndef AZUL_MODULE_EXPORT\r\n");
    code.push_str("namespace az_enum_detail {\r\n");
    // The template parameter is only there to make these static members
    // template members (→ external linkage, mergeable across TUs).
    code.push_str(&format!("template<class = void> struct {} {{\r\n", holder));
    for variant in &enum_def.variants {
        code.push_str(&format!(
            "    {} {} {} = {}_{};\r\n",
            member_kw, c_type_name, variant.name, c_type_name, variant.name
        ));
    }
    for (name, func) in enum_holder_functions(enum_def, ir) {
        let (sig, body) =
            enum_holder_function_signature(&name, func, enum_def, ir, config, standard);
        code.push_str(&format!("    static {} {}\r\n", sig, body));
    }
    code.push_str("};\r\n");
    // Out-of-line definitions so the members are ODR-usable (address-taking,
    // reference binding) — one line each, still header-only via the template.
    for variant in &enum_def.variants {
        code.push_str(&format!(
            "template<class T> {} {} {}<T>::{};\r\n",
            def_kw, c_type_name, holder, variant.name
        ));
    }
    code.push_str("} // namespace az_enum_detail\r\n");
    if is_cpp03 {
        code.push_str(&format!(
            "typedef az_enum_detail::{}<> {};\r\n\r\n",
            holder, enum_name
        ));
    } else {
        code.push_str(&format!(
            "using {} = az_enum_detail::{}<>;\r\n",
            enum_name, holder
        ));
    }
    code.push_str("#endif // AZUL_MODULE_EXPORT\r\n\r\n");
    code
}

/// Emit non-prefixed aliases for the raw C callback fn-ptr typedefs
/// (`using LayoutCallbackType = AzLayoutCallbackType;`). The callback
/// registration methods take these raw fn-ptr types, so aliasing them lets
/// the generated method signatures (and user code holding fn ptrs) drop the
/// `Az` prefix. Sorted by name so the output is stable across regens.
/// `use_typedef` switches to C++03 `typedef` syntax.
pub fn generate_callback_typedef_aliases(
    ir: &CodegenIR,
    config: &CodegenConfig,
    use_typedef: bool,
) -> String {
    let mut cbs: Vec<&CallbackTypedefDef> = ir
        .callback_typedefs
        .iter()
        .filter(|cb| config.should_include_type(&cb.name))
        .collect();
    cbs.sort_by(|a, b| a.name.cmp(&b.name));
    if cbs.is_empty() {
        return String::new();
    }
    let mut code = String::new();
    code.push_str("// Callback fn-ptr typedef aliases. These ARE the C types, so a user\r\n");
    code.push_str("// callback is defined with the C parameter and return types - spelled\r\n");
    code.push_str("// `ffi::RefAny`, `ffi::CallbackInfo`, `ffi::Update` (see namespace ffi) -\r\n");
    code.push_str("// because a function-pointer type has to match the C signature exactly.\r\n");
    for cb in cbs {
        let c_name = config.apply_prefix(&cb.name);
        if use_typedef {
            code.push_str(&format!("typedef {} {};\r\n", c_name, cb.name));
        } else {
            code.push_str(&format!("using {} = {};\r\n", cb.name, c_name));
        }
    }
    code.push_str("\r\n");
    code
}

// ============================================================================
// namespace azul::ffi - the raw C types under their unprefixed names
// ============================================================================

/// Every C type the header can name, as `(unprefixed, prefixed)` pairs sorted
/// by name: structs, enums (unit and tagged), the callback fn-ptr typedefs and
/// the type aliases lang_c emits a typedef for. Generic templates have no C
/// type and are left out, mirroring lang_c. Shared by the header (which
/// declares `namespace ffi`) and the module partition (which re-exports it).
pub fn ffi_alias_pairs(ir: &CodegenIR, config: &CodegenConfig) -> Vec<(String, String)> {
    use std::collections::BTreeMap;
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for s in &ir.structs {
        if !config.should_include_type(&s.name) || !s.generic_params.is_empty() {
            continue;
        }
        names.insert(s.name.clone(), config.apply_prefix(&s.name));
    }
    for e in &ir.enums {
        if !config.should_include_type(&e.name) || !e.generic_params.is_empty() {
            continue;
        }
        names.insert(e.name.clone(), config.apply_prefix(&e.name));
    }
    for cb in &ir.callback_typedefs {
        if !config.should_include_type(&cb.name) {
            continue;
        }
        names.insert(cb.name.clone(), config.apply_prefix(&cb.name));
    }
    for ta in &ir.type_aliases {
        if !config.should_include_type(&ta.name) {
            continue;
        }
        // lang_c emits a typedef for a monomorphized alias and for a plain
        // one; a generic alias without a monomorphized form has no C type.
        if ta.monomorphized_def.is_none() && (ta.target.contains('<') || ta.target.contains('>')) {
            continue;
        }
        names.insert(ta.name.clone(), config.apply_prefix(&ta.name));
    }
    names.into_iter().collect()
}

/// Emit `namespace ffi { using RefAny = AzRefAny; ... }` inside `namespace
/// azul`. This is what lets a program be written without a single `Az`
/// identifier: the wrapper classes cover everything that is owned, and the
/// C types a callback signature has to spell get their unprefixed names
/// here. `use_typedef` switches to C++03 `typedef` syntax.
///
/// Guarded by `AZUL_MODULE_EXPORT` like the enum constant namespaces: the
/// module partition re-declares the namespace in its exported purview.
pub fn generate_ffi_aliases(ir: &CodegenIR, config: &CodegenConfig, use_typedef: bool) -> String {
    let pairs = ffi_alias_pairs(ir, config);
    let mut code = String::new();
    code.push_str("// namespace azul::ffi - the raw C types under their unprefixed names\r\n");
    code.push_str("// (`ffi::RefAny` is `AzRefAny`). A callback crosses the C ABI, so its\r\n");
    code.push_str("// parameters and return value are the C types; spell them `ffi::` and\r\n");
    code.push_str("// adopt them into the owning wrappers inside the body:\r\n");
    code.push_str("//\r\n");
    code.push_str("//     ffi::Update on_click(ffi::RefAny data, ffi::CallbackInfo info) {\r\n");
    code.push_str("//         RefAny model(data);\r\n");
    code.push_str("//         ...\r\n");
    code.push_str("//         return Update::RefreshDom;\r\n");
    code.push_str("//     }\r\n");
    code.push_str("//\r\n");
    code.push_str("// A wrapper converts back to its C type with `release()`, or implicitly\r\n");
    code.push_str("// from an r-value in C++11 and later (`return Dom::create_body();`).\r\n");
    code.push_str("#ifndef AZUL_MODULE_EXPORT\r\n");
    code.push_str("namespace ffi {\r\n");
    for (name, c_name) in &pairs {
        if use_typedef {
            code.push_str(&format!("    typedef {} {};\r\n", c_name, name));
        } else {
            code.push_str(&format!("    using {} = {};\r\n", name, c_name));
        }
    }
    code.push_str("} // namespace ffi\r\n");
    code.push_str("#endif // AZUL_MODULE_EXPORT\r\n\r\n");
    code
}

// ============================================================================
// Tagged unions: `X::Tag::Variant` discriminants + `X::variant(...)` constructors
// ============================================================================

/// The variant constructors of a tagged union, in variant order, paired with
/// the snake_case C++ spelling each gets (`AzEventFilter_hover` -> `hover`,
/// `AzRibbonItem_smallButton` -> `small_button`, a keyword gets its trailing
/// underscore). Two variants that collapse to one spelling keep the first.
pub fn union_variant_constructors<'a>(
    enum_def: &EnumDef,
    ir: &'a CodegenIR,
) -> Vec<(String, &'a FunctionDef)> {
    use std::collections::BTreeSet;
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for f in ir.functions.iter().filter(|f| {
        f.class_name == enum_def.name && matches!(f.kind, FunctionKind::EnumVariantConstructor)
    }) {
        let name = escape_method_name(&variant_to_snake(&f.method_name));
        if seen.insert(name.clone()) {
            out.push((name, f));
        }
    }
    out
}

/// One `static AzX name(args) { return AzX_name(args); }` line of a union
/// holder (without the leading indentation and the `static`/`inline` keyword,
/// which differ between the namespace and the template-holder forms).
fn union_variant_constructor_signature(
    name: &str,
    func: &FunctionDef,
    enum_def: &EnumDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> (String, String) {
    let c_type = config.apply_prefix(&enum_def.name);
    let args = generate_args_signature_ex(&func.args, ir, config, false, &enum_def.name, false);
    let call = generate_call_args_ex(&func.args, ir, config, false, &enum_def.name, false);
    (
        format!("{} {}({})", c_type, name, args),
        format!("{{ return {}({}); }}", func.c_name, call),
    )
}

/// The api.json-DECLARED functions of an enum class - its constructors, its
/// static methods and its instance methods - paired with the C++ spelling
/// each gets inside the enum's holder.
///
/// A struct hangs these off its wrapper class. An enum has no wrapper class,
/// so until this existed they were emitted nowhere at all: `CssProperty`'s
/// 229 api.json constructors (`CssProperty::text_color(...)`, the whole
/// property family), `SvgPathElement::get_bounds`, `Instant::now`,
/// `MapTheme::stylesheet` - every one exported by libazul and unreachable
/// from C++ in all six dialects.
///
/// What is deliberately NOT here:
///   * `EnumVariantConstructor` - [`union_variant_constructors`] emits those, and the IR builder
///     already drops a variant constructor whose C symbol an api.json constructor claims first
///     (`AzPixelValueOrSystem_value`), so the two lists never overlap.
///   * the trait entry points (`_partialEq`, `_deepCopy`, `_createDefault`, ...) -
///     [`generate_freefn_trait_helpers`] emits those as overloaded free functions.
///   * `_delete` - it belongs to `Owned<T>` (see [`generate_owned_guards`]); a holder function that
///     freed a value the caller still holds by value is a double free.
pub fn enum_holder_functions<'a>(
    enum_def: &EnumDef,
    ir: &'a CodegenIR,
) -> Vec<(String, &'a FunctionDef)> {
    use std::collections::BTreeSet;
    // A unit enum's holder carries its variants as CONSTANTS at the very
    // scope these functions land in, so a function that spells one of them
    // would redeclare the constant rather than overload anything. (A tagged
    // union keeps its discriminants one scope deeper, in `Tag`, and cannot
    // collide.)
    let reserved: BTreeSet<&str> = if enum_def.is_union {
        BTreeSet::new()
    } else {
        enum_def.variants.iter().map(|v| v.name.as_str()).collect()
    };
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for f in ir
        .functions
        .iter()
        .filter(|f| f.class_name == enum_def.name && f.kind.is_api_function())
    {
        let name = escape_method_name(&f.method_name);
        if reserved.contains(name.as_str()) {
            continue;
        }
        // Same name AND same parameter types is a redefinition, not an
        // overload. Two api.json names can collapse onto one C++ spelling
        // (`new` and `new_` both escape to `new_`), so key on the shape.
        let shape: Vec<&str> = f.args.iter().map(|a| a.type_name.as_str()).collect();
        if !seen.insert(format!("{}({})", name, shape.join(","))) {
            continue;
        }
        out.push((name, f));
    }
    out
}

/// One `Ret name(args) { return AzX_name(args); }` pair for an api.json
/// function of an enum class - the [`union_variant_constructor_signature`]
/// of [`enum_holder_functions`], minus the leading indentation and the
/// `static`/`inline` keyword the two holder forms differ in.
///
/// An enum has no wrapper object to be the receiver, so an INSTANCE method
/// takes the value as its first parameter, spelled exactly the way the C
/// symbol takes it: `&self` -> `const AzX& self` (passed as `&self`),
/// `&mut self` -> `AzX& self`, and a CONSUMING `self` -> `AzX self` passed
/// by value, which is what a wrapper class's `release()` hands over.
///
/// A return type that has a wrapper class is handed to that wrapper, so the
/// value it owns is freed exactly once by the wrapper's destructor instead of
/// leaking; C++03's non-copyable wrappers take the Colvin-Gibbons `Proxy`
/// route, the same one the wrapper-class method bodies use.
fn enum_holder_function_signature(
    name: &str,
    func: &FunctionDef,
    enum_def: &EnumDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) -> (String, String) {
    let c_type = config.apply_prefix(&enum_def.name);
    let substitute = should_substitute_callbacks(func);
    // Only an INSTANCE method has a receiver. A constructor or static method
    // whose first argument happens to be of the class's own type (or named
    // after it) must not have that argument turned into one - `is_self_arg`
    // recognizes the shape, not the role.
    let has_self =
        matches!(func.kind, FunctionKind::Method | FunctionKind::MethodMut) && func_has_self(func);
    let self_ref_kind = func.args.first().map(|a| a.ref_kind);
    let self_is_value = has_self && self_ref_kind == Some(ArgRefKind::Owned);

    let mut params: Vec<String> = Vec::new();
    let mut call: Vec<String> = Vec::new();
    if has_self {
        params.push(match self_ref_kind {
            Some(ArgRefKind::Owned) => format!("{} self", c_type),
            Some(ArgRefKind::RefMut) | Some(ArgRefKind::PtrMut) => format!("{}& self", c_type),
            _ => format!("const {}& self", c_type),
        });
        call.push(if self_is_value { "self" } else { "&self" }.to_string());
    }
    let rest_params =
        generate_args_signature_ex(&func.args, ir, config, has_self, &enum_def.name, substitute);
    if !rest_params.is_empty() {
        params.push(rest_params);
    }
    let rest_call =
        generate_call_args_ex(&func.args, ir, config, has_self, &enum_def.name, substitute);
    if !rest_call.is_empty() {
        call.push(rest_call);
    }

    let return_type = func.return_type.as_deref().unwrap_or("");
    let cpp_return = get_cpp_return_type(func.return_type.as_deref(), ir);
    let invocation = format!("{}({})", func.c_name, call.join(", "));
    let body = if cpp_return == "void" {
        format!("{{ {}; }}", invocation)
    } else if type_has_wrapper(return_type, ir) {
        if !standard.has_move_semantics() && type_needs_proxy_for_cpp03(return_type, ir) {
            format!(
                "{{ {r}::Proxy _p({c}); return _p; }}",
                r = cpp_return,
                c = invocation
            )
        } else {
            format!("{{ return {}({}); }}", cpp_return, invocation)
        }
    } else {
        format!("{{ return {}; }}", invocation)
    };
    (
        format!("{} {}({})", cpp_return, name, params.join(", ")),
        body,
    )
}

/// Emit the C++17+ form of a tagged-union holder: a namespace that carries the
/// discriminants as `X::Tag::Variant` (typed `AzX_Tag`, so they compare with
/// the `tag` byte of every variant struct) and the variant constructors as
/// `X::variant(payload)` (returning the raw C union, which the wrapper methods
/// take by value). Mirrors [`generate_enum_constants_namespace`]: `X` was a
/// plain `using X = AzX;` before, and a namespace cannot share a name with a
/// type, so the C type moves to `ffi::X`. `indent` prefixes every line (the
/// module partition nests the namespace one level deeper).
///
/// The api.json functions the enum declares itself ([`enum_holder_functions`])
/// land in the same namespace, so `CssProperty::text_color(c)` and
/// `SvgPathElement::get_bounds(e)` read like the wrapper-class methods of any
/// struct.
pub fn generate_union_holder_namespace(
    enum_def: &EnumDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    indent: &str,
    standard: CppStandard,
) -> String {
    let enum_name = &enum_def.name;
    let c_type = config.apply_prefix(enum_name);
    let mut code = String::new();
    code.push_str(&format!("{}namespace {} {{\r\n", indent, enum_name));
    code.push_str(&format!("{}    namespace Tag {{\r\n", indent));
    for variant in &enum_def.variants {
        code.push_str(&format!(
            "{}        inline constexpr {ct}_Tag {v} = {ct}_Tag_{v};\r\n",
            indent,
            ct = c_type,
            v = variant.name
        ));
    }
    code.push_str(&format!("{}    }} // namespace Tag\r\n", indent));
    for (name, func) in union_variant_constructors(enum_def, ir) {
        let (sig, body) = union_variant_constructor_signature(&name, func, enum_def, ir, config);
        code.push_str(&format!("{}    inline {} {}\r\n", indent, sig, body));
    }
    for (name, func) in enum_holder_functions(enum_def, ir) {
        let (sig, body) =
            enum_holder_function_signature(&name, func, enum_def, ir, config, standard);
        code.push_str(&format!("{}    inline {} {}\r\n", indent, sig, body));
    }
    code.push_str(&format!("{}}} // namespace {}\r\n", indent, enum_name));
    code
}

/// ODR-safe pre-C++17 form of [`generate_union_holder_namespace`], built the
/// same way as [`generate_enum_constants_extern`]: the discriminants are
/// static members of a nested `Tag` struct inside a class template (external
/// linkage, one address program-wide), the variant constructors are static
/// member functions, and `X` is a typedef/alias of the template instance.
pub fn generate_union_holder_extern(
    enum_def: &EnumDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) -> String {
    let is_cpp03 = standard == CppStandard::Cpp03;
    let enum_name = &enum_def.name;
    let c_type = config.apply_prefix(enum_name);
    let member_kw = if is_cpp03 {
        "static const"
    } else {
        "static constexpr"
    };
    let def_kw = if is_cpp03 { "const" } else { "constexpr" };
    let holder = format!("{}_consts_", enum_name);

    let mut code = String::new();
    code.push_str("#ifndef AZUL_MODULE_EXPORT\r\n");
    code.push_str("namespace az_enum_detail {\r\n");
    code.push_str(&format!("template<class = void> struct {} {{\r\n", holder));
    code.push_str("    struct Tag {\r\n");
    for variant in &enum_def.variants {
        code.push_str(&format!(
            "        {} {ct}_Tag {v} = {ct}_Tag_{v};\r\n",
            member_kw,
            ct = c_type,
            v = variant.name
        ));
    }
    code.push_str("    };\r\n");
    for (name, func) in union_variant_constructors(enum_def, ir) {
        let (sig, body) = union_variant_constructor_signature(&name, func, enum_def, ir, config);
        code.push_str(&format!("    static {} {}\r\n", sig, body));
    }
    for (name, func) in enum_holder_functions(enum_def, ir) {
        let (sig, body) =
            enum_holder_function_signature(&name, func, enum_def, ir, config, standard);
        code.push_str(&format!("    static {} {}\r\n", sig, body));
    }
    code.push_str("};\r\n");
    for variant in &enum_def.variants {
        code.push_str(&format!(
            "template<class T> {} {ct}_Tag {h}<T>::Tag::{v};\r\n",
            def_kw,
            ct = c_type,
            h = holder,
            v = variant.name
        ));
    }
    code.push_str("} // namespace az_enum_detail\r\n");
    if is_cpp03 {
        code.push_str(&format!(
            "typedef az_enum_detail::{}<> {};\r\n",
            holder, enum_name
        ));
    } else {
        code.push_str(&format!(
            "using {} = az_enum_detail::{}<>;\r\n",
            enum_name, holder
        ));
    }
    code.push_str("#endif // AZUL_MODULE_EXPORT\r\n\r\n");
    code
}

/// Is this enum one the dialect header spells as a holder - i.e. neither a
/// generic template nor an Option/Result union (those get a synthesized
/// wrapper class instead, see `synthesize_option_result_structs`)?
pub fn enum_gets_holder(enum_def: &EnumDef, config: &CodegenConfig) -> bool {
    config.should_include_type(&enum_def.name)
        && enum_def.generic_params.is_empty()
        && !matches!(
            enum_def.category,
            TypeCategory::Option | TypeCategory::Result
        )
}

/// The one enum-wrapper emission every dialect uses: a unit enum becomes its
/// value-constant holder (`Update::RefreshDom`), a tagged union its
/// discriminant + constructor holder (`EventFilter::Tag::Hover`,
/// `EventFilter::hover(...)`). The C type of either is `ffi::X`.
pub fn generate_enum_wrapper_shared(
    code: &mut String,
    enum_def: &EnumDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) {
    if !enum_gets_holder(enum_def, config) {
        return;
    }
    if enum_def.is_union {
        code.push_str(&format!(
            "// {n} is a tagged union: ffi::{n} is the C type, {n}::Tag::V its discriminants, \
             {n}::v(...) its variant constructors\r\n",
            n = enum_def.name
        ));
        if standard >= CppStandard::Cpp17 {
            code.push_str("#ifndef AZUL_MODULE_EXPORT\r\n");
            code.push_str(&generate_union_holder_namespace(
                enum_def, ir, config, "", standard,
            ));
            code.push_str("#endif // AZUL_MODULE_EXPORT\r\n\r\n");
        } else {
            code.push_str(&generate_union_holder_extern(
                enum_def, ir, config, standard,
            ));
        }
    } else if standard >= CppStandard::Cpp17 {
        code.push_str(&generate_enum_constants_namespace(
            enum_def,
            ir,
            config,
            "inline constexpr",
            standard,
        ));
    } else {
        code.push_str(&generate_enum_constants_extern(
            enum_def, ir, config, standard,
        ));
    }
}

// ============================================================================
// Vec construction from a std::vector (C++11 and later)
// ============================================================================

/// The pieces of `XVec::from_std_vector`: the element's wrapper class (if it
/// has one), its C type, and the C `copyFromPtr` symbol. `None` when the
/// method is not emitted: a `bool` element (`std::vector<bool>` has no
/// `data()`) or a Vec whose C API has no `copyFromPtr`.
fn vec_from_std_vector_parts(
    struct_def: &StructDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> Option<(Option<String>, String, String)> {
    if !has_vec_layout(struct_def) {
        return None;
    }
    let elem = get_vec_element_type(struct_def)?;
    if elem == "bool" {
        return None;
    }
    let copy_from_ptr = ir
        .functions
        .iter()
        .find(|f| f.class_name == struct_def.name && f.method_name == "copy_from_ptr")?
        .c_name
        .clone();
    let c_elem = if is_primitive(&elem) {
        primitive_to_c(&elem)
    } else {
        config.apply_prefix(&elem)
    };
    let wrapper = if type_has_wrapper(&elem, ir) {
        Some(elem)
    } else {
        None
    };
    Some((wrapper, c_elem, copy_from_ptr))
}

/// In-class declaration of `static XVec from_std_vector(const
/// std::vector<Elem>& items)` for a Vec wrapper class (C++11 and later).
/// The C API grows a Vec only through `copyFromPtr`, which clones `len`
/// contiguous C values; a `std::vector` of wrapper objects is not contiguous
/// C values (each wrapper carries its ownership flag), so the definition
/// stages the values into a `std::vector<AzElem>` first. The wrappers keep
/// owning their originals and free them as usual. Elements without a wrapper
/// class (primitives, raw C enums and structs) are copied straight from the
/// caller's buffer.
///
/// Declaration and definition are split like every other method: the body
/// touches the element wrapper (`item.inner()`), which is only forward-declared
/// where the Vec class sits - `StringVec` precedes `String`.
pub fn generate_vec_from_std_vector_decl(
    struct_def: &StructDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> String {
    let (wrapper, c_elem, _) = match vec_from_std_vector_parts(struct_def, ir, config) {
        Some(p) => p,
        None => return String::new(),
    };
    let elem_ty = wrapper.unwrap_or(c_elem);
    format!(
        "    static {cls} from_std_vector(const std::vector<{elem}>& items);\r\n",
        cls = struct_def.name,
        elem = elem_ty,
    )
}

/// Out-of-line definition matching [`generate_vec_from_std_vector_decl`];
/// emitted with the other method implementations, after every class is
/// complete.
pub fn generate_vec_from_std_vector_impl(
    struct_def: &StructDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
) -> String {
    let (wrapper, c_elem, copy_from_ptr) = match vec_from_std_vector_parts(struct_def, ir, config) {
        Some(p) => p,
        None => return String::new(),
    };
    let class_name = &struct_def.name;
    match wrapper {
        Some(elem) => format!(
            "inline {cls} {cls}::from_std_vector(const std::vector<{elem}>& items) {{\r\n    \
             std::vector<{celem}> raw;\r\n    raw.reserve(items.size());\r\n    for (const \
             {elem}& item : items) raw.push_back(item.inner());\r\n    return \
             {cls}({cfn}(raw.data(), raw.size()));\r\n}}\r\n\r\n",
            cls = class_name,
            elem = elem,
            celem = c_elem,
            cfn = copy_from_ptr,
        ),
        None => format!(
            "inline {cls} {cls}::from_std_vector(const std::vector<{celem}>& items) {{\r\n    \
             return {cls}({cfn}(items.data(), items.size()));\r\n}}\r\n\r\n",
            cls = class_name,
            celem = c_elem,
            cfn = copy_from_ptr,
        ),
    }
}

/// Emit the constructors that let a parameter of an Option type take
/// `std::nullopt`, a `std::optional<T>` or the value itself (C++17 and
/// later): `FileDialog::openDirectory("Pick", std::nullopt, ...)`. A wrapper
/// payload is moved in (`release()`); the template takes anything the
/// payload type can be built from (a string literal for a `String`).
pub fn emit_option_from_std_optional(
    code: &mut String,
    class_name: &str,
    c_type_name: &str,
    inner_type: &str,
    c_inner_type: &str,
    ir: &CodegenIR,
) {
    let wrapped = type_has_wrapper(inner_type, ir);
    let payload = if wrapped { inner_type } else { c_inner_type };
    let from_optional = if wrapped {
        "std::move(*v).release()"
    } else {
        "*v"
    };
    let from_value = if wrapped {
        format!("{}(std::forward<U>(u)).release()", payload)
    } else {
        format!("{}(std::forward<U>(u))", payload)
    };
    code.push_str(&format!(
        "    {c}(std::nullopt_t) noexcept : inner_({ct}_none()) {{}}\r\n",
        c = class_name,
        ct = c_type_name
    ));
    code.push_str(&format!(
        "    {c}(std::optional<{p}> v) : inner_(v ? {ct}_some({f}) : {ct}_none()) {{}}\r\n",
        c = class_name,
        p = payload,
        ct = c_type_name,
        f = from_optional
    ));
    code.push_str(&format!(
        "    template <class U, class = std::enable_if_t<std::is_constructible<{p}, U&&>::value && \
         !std::is_same<std::decay_t<U>, {c}>::value && !std::is_same<std::decay_t<U>, {ct}>::value>>\r\n",
        p = payload,
        c = class_name,
        ct = c_type_name
    ));
    code.push_str(&format!(
        "    {c}(U&& u) : inner_({ct}_some({v})) {{}}\r\n",
        c = class_name,
        ct = c_type_name,
        v = from_value
    ));
}

/// Emit `toStdOptional()` (+ the implicit `operator std::optional<T>`) for an
/// Option wrapper class (C++17 and later). When the payload has a
/// non-prefixed wrapper class, the conversion yields
/// `std::optional<Wrapper>` instead of the raw C payload struct:
///   - Copy payloads: `const`-qualified, wraps a bitwise copy (the wrapper for a Copy type is
///     itself copyable and owns nothing).
///   - Non-copy payloads: `&&`-qualified (consuming) — ownership of the payload transfers into the
///     wrapper and the Option resets to None, mirroring the C++23 `toStdExpected() &&` shape (no
///     double free).
///     Payloads without a wrapper class keep the historical raw-payload form.
pub fn emit_option_to_std_optional(
    code: &mut String,
    inner_type: &str,
    c_inner_type: &str,
    ir: &CodegenIR,
) {
    if !type_has_wrapper(inner_type, ir) {
        code.push_str(&format!(
            "    std::optional<{}> toStdOptional() const {{ return isSome() ? \
             std::optional<{}>(inner_.Some.payload) : std::nullopt; }}\r\n",
            c_inner_type, c_inner_type
        ));
        code.push_str(&format!(
            "    operator std::optional<{}>() const {{ return toStdOptional(); }}\r\n",
            c_inner_type
        ));
        return;
    }
    let payload_is_copy = ir
        .find_struct(inner_type)
        .map(|s| s.traits.is_copy)
        .unwrap_or(false);
    if payload_is_copy {
        code.push_str(&format!(
            "    std::optional<{w}> toStdOptional() const {{ return isSome() ? \
             std::optional<{w}>({w}(inner_.Some.payload)) : std::nullopt; }}\r\n",
            w = inner_type
        ));
        code.push_str(&format!(
            "    operator std::optional<{w}>() const {{ return toStdOptional(); }}\r\n",
            w = inner_type
        ));
    } else {
        code.push_str(&format!(
            "    std::optional<{w}> toStdOptional() && {{ if (!isSome()) return std::nullopt; {c} \
             v = inner_.Some.payload; inner_ = {{}}; return std::optional<{w}>({w}(v)); }}\r\n",
            w = inner_type,
            c = c_inner_type
        ));
        code.push_str(&format!(
            "    operator std::optional<{w}>() && {{ return std::move(*this).toStdOptional(); \
             }}\r\n",
            w = inner_type
        ));
    }
}

/// Emit the `std::optional`-spelled accessors every Option wrapper carries in
/// addition to `isSome()` / `unwrap()` (all dialects, C++03 included):
///   - `has_value()`: alias of `isSome()`.
///   - `value()`: for a payload WITHOUT a wrapper class (primitives, plain
///     enums) a `const` reference to the raw payload, like `unwrap() const`.
///     For a payload WITH a wrapper class it returns that wrapper by value:
///     a Copy payload is wrapped in place (its wrapper owns nothing); a
///     non-Copy payload is MOVED out into the wrapper and this Option resets
///     to None - the l-value counterpart of `toStdOptional() &&`, so the
///     payload has exactly one owner and no double free.
///   Precondition (as for `std::optional::value()`, which throws): `isSome()`.
///   These headers never throw, so a violation aborts instead of handing out
///   a wrapper over a zeroed payload whose destructor would then free garbage.
pub fn emit_option_std_optional_aliases(
    code: &mut String,
    inner_type: &str,
    c_inner_type: &str,
    ir: &CodegenIR,
    standard: CppStandard,
) {
    let abort_fn = if standard.has_move_semantics() {
        "std::abort"
    } else {
        "abort"
    };
    code.push_str("    // std::optional-style spellings (has_value / value)\r\n");
    code.push_str("    bool has_value() const { return isSome(); }\r\n");
    if !type_has_wrapper(inner_type, ir) {
        code.push_str(&format!(
            "    const {c}& value() const {{ if (!isSome()) {abort}(); return \
             inner_.Some.payload; }}\r\n",
            c = c_inner_type,
            abort = abort_fn
        ));
        return;
    }
    let payload_is_copy = ir
        .find_struct(inner_type)
        .map(|s| s.traits.is_copy)
        .unwrap_or(false);
    if payload_is_copy {
        code.push_str(&format!(
            "    {w} value() const {{ if (!isSome()) {abort}(); return {w}(inner_.Some.payload); \
             }}\r\n",
            w = inner_type,
            abort = abort_fn
        ));
    } else {
        // Reset to None: `None` is enumerator 0 of every Option tag enum, so a
        // zeroed union IS the None state and the destructor then drops nothing.
        let reset = if standard.has_move_semantics() {
            "inner_ = {};"
        } else {
            "memset(&inner_, 0, sizeof(inner_));"
        };
        code.push_str(&format!(
            "    {w} value() {{ if (!isSome()) {abort}(); {c} v = inner_.Some.payload; {reset} \
             return {w}(v); }}\r\n",
            w = inner_type,
            c = c_inner_type,
            abort = abort_fn,
            reset = reset
        ));
    }
}

/// Emit `unwrap()` on a Result wrapper: the Ok payload, or a report of the error on `stderr` and
/// an abort (the same contract as `Option::value()`: these headers never throw).
///
/// The Ok payload moves out of the Result into its wrapper class, a plain value, or nothing for a
/// Result that carries no value. The error is written with the debug text of its type, when the
/// type has one.
pub fn emit_result_unwrap(
    code: &mut String,
    result_name: &str,
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) {
    let Some(enum_def) = ir.enums.iter().find(|e| e.name == result_name) else {
        return;
    };
    let payload = |name: &str| -> Option<String> {
        let v = enum_def.variants.iter().find(|v| v.name == name)?;
        match &v.kind {
            EnumVariantKind::Tuple(p) => p.first().map(|(t, _)| t.clone()),
            _ => None,
        }
    };
    let Some(err_t) = payload("Err") else {
        return;
    };
    let c_of = |t: &str| {
        if is_primitive(t) {
            primitive_to_c(t)
        } else {
            config.apply_prefix(t)
        }
    };
    let (abort_fn, puts_fn, putc_fn) = if standard.has_move_semantics() {
        ("std::abort", "std::fputs", "std::fputc")
    } else {
        ("abort", "fputs", "fputc")
    };
    let move_qualifier = if standard.has_move_semantics() { " &&" } else { "" };
    let (return_type, take) = match payload("Ok") {
        None => ("void".to_string(), String::new()),
        Some(ok_t) if type_has_wrapper(&ok_t, ir) => (
            ok_t.clone(),
            format!("owned_ = false; return {}(inner_.Ok.payload);", ok_t),
        ),
        Some(ok_t) => (
            c_of(&ok_t),
            "owned_ = false; return inner_.Ok.payload;".to_string(),
        ),
    };
    let mut report = format!("{puts_fn}(\"azul: unwrap() on an Err result: \", stderr); ");
    if ir.find_struct(&err_t).is_some_and(|s| s.traits.is_debug) {
        report.push_str(&format!(
            "AzString s = {c}_toDbgString(&inner_.Err.payload); \
             AzU8Vec text = AzString_toCStr(&s); \
             {puts_fn}((const char*)text.ptr, stderr); \
             AzU8Vec_delete(&text); AzString_delete(&s); ",
            c = c_of(&err_t),
        ));
    }
    report.push_str(&format!("{putc_fn}('\\n', stderr); {abort_fn}();"));
    code.push_str("    // unwrap(): the Ok value, or the error on stderr and an abort\r\n");
    code.push_str(&format!(
        "    {return_type} unwrap(){move_qualifier} {{ if (!isOk()) {{ {report} }} {take} }}\r\n"
    ));
}

/// C++23 feature gate for the deducing-`this` builder form.
/// `__cpp_explicit_this_parameter` (P0847, value 202110L) is defined by
/// clang 18+, gcc 14+ and MSVC 19.32+; an older compiler driven with
/// `-std=c++23` / `-std=c++2b` (the CI's clang 14, Apple clang 16) does not
/// define it and gets the classic value-`this` builder overloads instead, so
/// azul23.hpp compiles on both. Emitted right after the includes; empty below
/// C++23.
pub fn generate_deducing_this_feature_macro(standard: CppStandard) -> String {
    if standard < CppStandard::Cpp23 {
        return String::new();
    }
    let mut code = String::new();
    code.push_str("// Deducing-`this` (P0847) builder methods: `template<class Self> auto\r\n");
    code.push_str("// with_xxx(this Self&& self, ...)` - one body for l-values and r-values.\r\n");
    code.push_str("// Gated on the feature-test macro so a -std=c++23 compiler that predates\r\n");
    code.push_str(
        "// P0847 (clang < 18, gcc < 14, Apple clang < 17) still gets the classic form.\r\n",
    );
    code.push_str(
        "#if defined(__cpp_explicit_this_parameter) && __cpp_explicit_this_parameter >= \
         202110L\r\n",
    );
    code.push_str("#define AZUL_HAS_DEDUCING_THIS 1\r\n");
    code.push_str("#else\r\n");
    code.push_str("#define AZUL_HAS_DEDUCING_THIS 0\r\n");
    code.push_str("#endif\r\n\r\n");
    code
}

/// Generate the `azul.cppm` module partition file. Emitted alongside
/// `azul20.hpp` / `azul23.hpp` so users on a modules-aware toolchain can
/// `import azul;` instead of `#include "azul20.hpp"`.
///
/// The class-name list comes from iterating `ir.structs` and filtering with
/// the same predicates the header itself uses for forward declarations
/// (`should_skip_class`, `renders_as_type_alias`).
pub fn generate_module_partition(
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) -> String {
    let header_name = standard.header_filename();
    let mut code = String::new();
    code.push_str("// Auto-generated module interface unit for the Azul C++ wrapper.\r\n");
    code.push_str("// Build its binary module interface (BMI) once, then `import azul;`\r\n");
    code.push_str(
        "// instead of `#include \"azul20.hpp\"`. Needs azul.h + azul20.hpp next to it.\r\n",
    );
    code.push_str("//\r\n");
    code.push_str("//   clang (16+):\r\n");
    code.push_str("//     clang++ -std=c++20 --precompile azul.cppm -o azul.pcm\r\n");
    code.push_str(
        "//     clang++ -std=c++20 -fmodule-file=azul=azul.pcm hello-world.cpp azul.pcm \
         -L. -lazul -o hello-world\r\n",
    );
    code.push_str("//   gcc (11+; writes gcm.cache/azul.gcm next to the object):\r\n");
    code.push_str("//     g++ -std=c++20 -fmodules-ts -c azul.cppm -o azul.o\r\n");
    code.push_str(
        "//     g++ -std=c++20 -fmodules-ts hello-world.cpp azul.o -L. -lazul -o hello-world\r\n",
    );
    code.push_str("//   msvc (VS 2022): cl /std:c++20 /EHsc /interface /TP /c azul.cppm, then\r\n");
    code.push_str(
        "//     cl /std:c++20 /EHsc /reference azul=azul.ifc hello-world.cpp azul.obj\r\n",
    );
    code.push_str("//\r\n");
    code.push_str(
        "// (`-fmodules` alone is clang's Objective-C/header-modules switch and never\r\n",
    );
    code.push_str("// produces a BMI; `--precompile` does.)\r\n\r\n");
    code.push_str("module;\r\n");
    // Suppress the header's own unit-enum constant namespaces in the global
    // module fragment so we can re-declare them, exported, in the purview
    // below (a module-attached re-declaration can't collide with a
    // global-fragment one). See generate_enum_constants_namespace.
    code.push_str("#define AZUL_MODULE_EXPORT 1\r\n");
    code.push_str(&format!("#include \"{}\"\r\n", header_name));
    code.push_str("export module azul;\r\n\r\n");
    code.push_str("export namespace azul {\r\n");

    // Synthesized Option/Result wrappers also count as exported names.
    let synthesized = synthesize_option_result_structs(ir);
    let mut all_structs: Vec<&StructDef> = ir.structs.iter().collect();
    all_structs.extend(synthesized.iter());
    all_structs.sort_by_key(|s| s.sort_order);

    for struct_def in &all_structs {
        if !config.should_include_type(&struct_def.name) {
            continue;
        }
        if should_skip_class(struct_def) || renders_as_type_alias(struct_def) {
            continue;
        }
        code.push_str(&format!("    using azul::{};\r\n", struct_def.name));
    }
    // RefAny carries the template-reflection API (create<T>, type_id<T>,
    // downcast_ref<T>, downcast_mut<T>) as members. The concept is the only
    // namespace-level entry point that needs an explicit re-export.
    if standard >= CppStandard::Cpp20 {
        code.push_str("    using azul::ReflectableModel;\r\n");
    }

    // Unit-enum value constants (`azul::Update::RefreshDom`). The header's own
    // copies were suppressed via AZUL_MODULE_EXPORT above; re-declare them here
    // in the exported purview so `import azul;` consumers can spell them. The
    // C enumerators (AzUpdate_RefreshDom) come from the global-fragment
    // #include and are visible here. `inline constexpr` (C++20 is guaranteed
    // for the module).
    for enum_def in &ir.enums {
        if enum_def.is_union || !enum_gets_holder(enum_def, config) {
            continue;
        }
        let c_type_name = config.apply_prefix(&enum_def.name);
        code.push_str(&format!("    namespace {} {{\r\n", enum_def.name));
        for variant in &enum_def.variants {
            code.push_str(&format!(
                "        inline constexpr {ct} {v} = {ct}_{v};\r\n",
                ct = c_type_name,
                v = variant.name
            ));
        }
        code.push_str(&format!("    }} // namespace {}\r\n", enum_def.name));
    }

    // The tagged-union holders (`EventFilter::Tag::Hover`,
    // `EventFilter::hover(...)`) and `namespace ffi` are suppressed in the
    // header for the same reason and re-declared here, exported.
    for enum_def in &ir.enums {
        if !enum_def.is_union || !enum_gets_holder(enum_def, config) {
            continue;
        }
        code.push_str(&generate_union_holder_namespace(
            enum_def, ir, config, "    ", standard,
        ));
    }
    code.push_str("    namespace ffi {\r\n");
    for (name, c_name) in ffi_alias_pairs(ir, config) {
        code.push_str(&format!("        using {} = {};\r\n", name, c_name));
    }
    code.push_str("    } // namespace ffi\r\n");

    code.push_str("} // namespace azul\r\n");
    code
}

/// Emit `std::tuple_size`/`tuple_element` specializations + `get<I>`
/// overloads for every Result-categorized enum so users can write
/// `auto [ok, err] = std::move(result);` in C++17+.
///
/// The block must live outside `namespace azul` because the specializations
/// target `std::tuple_size` / `std::tuple_element`. ADL on the wrapper class
/// finds the `get<I>(azul::ResultXxx&&)` free functions in `namespace azul`.
pub fn generate_structured_binding_specs(ir: &CodegenIR) -> String {
    let mut code = String::new();
    let results: Vec<&EnumDef> = ir
        .enums
        .iter()
        .filter(|e| matches!(e.category, TypeCategory::Result) && e.generic_params.is_empty())
        .collect();
    if results.is_empty() {
        return code;
    }

    code.push_str(
        "// Structured-binding specializations: every ResultXxx wrapper destructures\r\n",
    );
    code.push_str("// to (std::optional<Ok>, std::optional<Err>).\r\n");

    // First emit get<I> ADL hooks inside namespace azul (one block).
    code.push_str("namespace azul {\r\n");
    for enum_def in &results {
        let (ok_t, err_t) = match get_result_payload_types(enum_def) {
            Some(p) => p,
            None => continue,
        };
        let c_ok = if is_primitive(&ok_t) {
            primitive_to_c(&ok_t)
        } else {
            format!("Az{}", ok_t)
        };
        let c_err = if is_primitive(&err_t) {
            primitive_to_c(&err_t)
        } else {
            format!("Az{}", err_t)
        };
        let class_name = &enum_def.name;
        code.push_str(&format!(
            "template<size_t I> auto get({}&& r) {{\r\n",
            class_name
        ));
        code.push_str(&format!(
            "    static_assert(I < 2, \"{} only has 2 elements (ok, err)\");\r\n",
            class_name
        ));
        code.push_str("    if constexpr (I == 0) {\r\n");
        code.push_str(&format!(
            "        return r.isOk() ? std::optional<{ok}>(std::move(r).inner().Ok.payload) : \
             std::optional<{ok}>{{}};\r\n",
            ok = c_ok,
        ));
        code.push_str("    } else {\r\n");
        code.push_str(&format!(
            "        return r.isErr() ? std::optional<{err}>(std::move(r).inner().Err.payload) : \
             std::optional<{err}>{{}};\r\n",
            err = c_err,
        ));
        code.push_str("    }\r\n");
        code.push_str("}\r\n");
    }
    code.push_str("} // namespace azul\r\n\r\n");

    // Now the std:: specializations (must live in `namespace std`).
    for enum_def in &results {
        let (ok_t, err_t) = match get_result_payload_types(enum_def) {
            Some(p) => p,
            None => continue,
        };
        let c_ok = if is_primitive(&ok_t) {
            primitive_to_c(&ok_t)
        } else {
            format!("Az{}", ok_t)
        };
        let c_err = if is_primitive(&err_t) {
            primitive_to_c(&err_t)
        } else {
            format!("Az{}", err_t)
        };
        let class_name = &enum_def.name;
        code.push_str(&format!(
            "template<> struct std::tuple_size<azul::{}> : std::integral_constant<size_t, 2> \
             {{}};\r\n",
            class_name
        ));
        code.push_str(&format!(
            "template<> struct std::tuple_element<0, azul::{}> {{ using type = std::optional<{}>; \
             }};\r\n",
            class_name, c_ok
        ));
        code.push_str(&format!(
            "template<> struct std::tuple_element<1, azul::{}> {{ using type = std::optional<{}>; \
             }};\r\n",
            class_name, c_err
        ));
    }
    code.push_str("\r\n");
    code
}

/// Synthesize a `StructDef` from an Option/Result-categorized `EnumDef`.
/// Lets the existing wrapper-class generation pass handle Option/Result types
/// without a parallel emission path.
///
/// The synthetic struct has empty `fields` (the C-side representation is a
/// `union`, accessed only via `inner_`), and inherits traits/derives/category
/// from the enum.
pub fn synthesize_option_result_structs(ir: &CodegenIR) -> Vec<StructDef> {
    ir.enums
        .iter()
        .filter(|e| matches!(e.category, TypeCategory::Option | TypeCategory::Result))
        .filter(|e| e.generic_params.is_empty())
        .map(|e| StructDef {
            name: e.name.clone(),
            doc: e.doc.clone(),
            fields: Vec::new(),
            external_path: e.external_path.clone(),
            module: e.module.clone(),
            derives: e.derives.clone(),
            has_explicit_derive: e.has_explicit_derive,
            custom_impls: Vec::new(),
            is_boxed: false,
            repr: e.repr.clone(),
            is_send_safe: e.is_send_safe,
            generic_params: Vec::new(),
            traits: e.traits.clone(),
            category: e.category,
            dependencies: e.dependencies.clone(),
            sort_order: e.sort_order,
            needs_forward_decl: e.needs_forward_decl,
            callback_wrapper_info: None,
        })
        .collect()
}

/// Check if a struct is Copy (can be trivially copied)
pub fn is_copy(struct_def: &StructDef) -> bool {
    struct_def.traits.is_copy
}

/// Check if a struct needs a destructor
pub fn needs_destructor(struct_def: &StructDef) -> bool {
    struct_def.traits.needs_delete()
}

/// Check if a struct has the Default trait
pub fn has_default(struct_def: &StructDef) -> bool {
    struct_def.traits.is_default
}

/// Check if a type is a callback wrapper and return its typedef name
/// For types like LayoutCallback, VirtualViewCallback, etc. that have a `cb` field
/// with a CallbackType typedef
pub fn get_callback_typedef_name(type_name: &str, ir: &CodegenIR) -> Option<String> {
    ir.find_struct(type_name)
        .and_then(|s| s.callback_wrapper_info.as_ref())
        .map(|info| info.callback_typedef_name.clone())
}

/// Get the element type of a Vec (from the ptr field)
pub fn get_vec_element_type(struct_def: &StructDef) -> Option<String> {
    struct_def
        .fields
        .iter()
        .find(|f| f.name == "ptr")
        .map(|f| f.type_name.clone())
        .filter(|t| t != "c_void" && t != "void")
}

/// Get the inner type of an Option. Looks up the sibling enum's `Some`
/// variant payload — the prefix-stripping fallback only fires for legacy
/// callers that don't have IR access.
pub fn get_option_inner_type(struct_def: &StructDef) -> Option<String> {
    struct_def
        .name
        .strip_prefix("Option")
        .map(|s| s.to_string())
}

/// IR-aware inner-type lookup: pulls from the sibling enum's `Some` payload
/// if available (handles primitive cases like `OptionU32` → `u32` correctly,
/// where the prefix-strip would yield `U32`).
pub fn get_option_inner_type_ir(struct_def: &StructDef, ir: &CodegenIR) -> Option<String> {
    if let Some(e) = ir.find_enum(&struct_def.name) {
        if let Some(t) = get_option_inner_from_enum(e) {
            return Some(t);
        }
    }
    get_option_inner_type(struct_def)
}

// ============================================================================
// Type Wrapper Detection
// ============================================================================

/// Check if a type has a C++ wrapper class (not a typedef or callback)
///
/// Must agree with `should_skip_class`: a type with no wrapper emitted should
/// not claim it has one, otherwise call sites will reference an undeclared
/// wrapper name and the header won't compile.
pub fn type_has_wrapper(type_name: &str, ir: &CodegenIR) -> bool {
    if let Some(struct_def) = ir.find_struct(type_name) {
        // Skip categories that should_skip_class() also skips
        if matches!(
            struct_def.category,
            TypeCategory::CallbackTypedef
                | TypeCategory::GenericTemplate
                | TypeCategory::DestructorOrClone
        ) {
            return false;
        }
        // Skip types that render as simple type aliases
        if struct_def.fields.is_empty() && struct_def.traits.is_copy {
            return false;
        }
        return true;
    }
    // Option/Result tagged-union enums get a synthesized wrapper class in C++
    // codegen, so they count as having a wrapper for argument/return-type
    // substitution purposes (only if non-generic).
    if let Some(enum_def) = ir.find_enum(type_name) {
        if matches!(
            enum_def.category,
            TypeCategory::Option | TypeCategory::Result
        ) && enum_def.generic_params.is_empty()
        {
            return true;
        }
    }
    false
}

/// Check if a type needs the Proxy path for C++03 (non-copy wrapper class)
pub fn type_needs_proxy_for_cpp03(type_name: &str, ir: &CodegenIR) -> bool {
    if !type_has_wrapper(type_name, ir) {
        return false;
    }
    if let Some(struct_def) = ir.find_struct(type_name) {
        return !struct_def.traits.is_copy;
    }
    false
}

// ============================================================================
// Class/Struct Classification
// ============================================================================

/// Check if a struct should be skipped (callbacks, generic templates)
///
/// `Recursive` types (`Xml`, `XmlNode`, `XmlNodeChildVec`) are NOT skipped:
/// the "infinite size" they cause is a Rust/Python wrapper-struct problem
/// (a wrapper holding itself by value). A C++ wrapper holds the complete C
/// struct `AzXml` and nothing else, and every class is forward-declared, so
/// they get an ordinary class - which is the only way `Xml::from_str` can be
/// spelled without the C symbol.
pub fn should_skip_class(struct_def: &StructDef) -> bool {
    matches!(
        struct_def.category,
        TypeCategory::CallbackTypedef |
        TypeCategory::GenericTemplate |
        // Note: VecRef types ARE included in C++ - they become simple wrapper classes
        // that expose ptr/len as std::span (C++20+) or raw pointers (earlier)
        TypeCategory::DestructorOrClone
    )
}

/// Check if a struct is a VecRef type (borrowed slice)
pub fn is_vecref_type(struct_def: &StructDef) -> bool {
    matches!(struct_def.category, TypeCategory::VecRef)
}

/// Check if a struct should render as a type alias instead of a class
pub fn renders_as_type_alias(struct_def: &StructDef) -> bool {
    // Option/Result wrappers always get a real class, even when their inner
    // payload is Copy and they look field-less to the rest of the pipeline.
    if matches!(
        struct_def.category,
        TypeCategory::Option | TypeCategory::Result
    ) {
        return false;
    }
    // Empty structs with Copy derive are just type aliases
    struct_def.fields.is_empty() && struct_def.traits.is_copy
}

/// Check if this is a simple enum (no data in variants)
pub fn is_simple_enum(enum_def: &EnumDef) -> bool {
    !enum_def.is_union
}

// ============================================================================
// Function Classification
// ============================================================================

/// Check if a function argument is a "self" parameter
pub fn is_self_arg(arg: &FunctionArg, class_name: &str) -> bool {
    // Self args have type_name == class_name and are the first arg
    arg.type_name == class_name || arg.name == "self" || arg.name == class_name.to_lowercase()
}

/// Check if a function has a self parameter
pub fn func_has_self(func: &FunctionDef) -> bool {
    func.args
        .first()
        .map(|a| is_self_arg(a, &func.class_name))
        .unwrap_or(false)
}

/// Check if a function is a "builder" method — an instance method whose
/// `method_name` is `with_*` or contains `_with_`. These are the methods
/// that, in C++23, get a `template<class Self> ... (this Self&& self, …)`
/// deducing-`this` form so they chain on l-values and r-values uniformly.
///
/// Static factories like `p_with_text` are excluded by the `func_has_self`
/// gate even though their name pattern matches.
pub fn is_builder_method(func: &FunctionDef) -> bool {
    if !func_has_self(func) {
        return false;
    }
    if !matches!(func.kind, FunctionKind::Method | FunctionKind::MethodMut) {
        return false;
    }
    func.method_name.starts_with("with_") || func.method_name.contains("_with_")
}

// ============================================================================
// Argument and Return Type Conversion
// ============================================================================

/// Convert a function argument to C++ type
/// If `substitute_callbacks` is true and the type is a callback wrapper,
/// use the raw C callback type instead (e.g., AzLayoutCallbackType instead of LayoutCallback)
pub fn arg_to_cpp_type_ex(
    arg: &FunctionArg,
    ir: &CodegenIR,
    config: &CodegenConfig,
    substitute_callbacks: bool,
) -> String {
    let base_type = &arg.type_name;

    // Check if this is a callback wrapper that should be substituted
    if substitute_callbacks {
        if let Some(callback_typedef) = get_callback_typedef_name(base_type, ir) {
            // Use the non-prefixed alias of the C fn-ptr typedef (e.g.
            // `LayoutCallbackType` = `AzLayoutCallbackType`). The alias is
            // emitted by generate_callback_typedef_aliases() right after the
            // forward declarations, so it is always in scope here. The alias
            // IS the C type, so user callbacks still have to be defined with
            // the raw C parameter structs (fn-ptr types must match exactly).
            return callback_typedef;
        }
    }

    if is_primitive(base_type) {
        let c_type = primitive_to_c(base_type);
        match arg.ref_kind {
            ArgRefKind::Ptr => format!("const {}*", c_type),
            ArgRefKind::PtrMut => format!("{}*", c_type),
            _ => c_type,
        }
    } else if type_has_wrapper(base_type, ir) {
        match arg.ref_kind {
            ArgRefKind::Ptr | ArgRefKind::Ref => format!("const {}&", base_type),
            ArgRefKind::PtrMut | ArgRefKind::RefMut => format!("{}&", base_type),
            ArgRefKind::Owned => base_type.clone(),
        }
    } else {
        let c_type = config.apply_prefix(base_type);
        match arg.ref_kind {
            ArgRefKind::Ptr => format!("const {}*", c_type),
            ArgRefKind::PtrMut => format!("{}*", c_type),
            _ => c_type,
        }
    }
}

/// Convert a function argument to C++ type (without callback substitution)
pub fn arg_to_cpp_type(arg: &FunctionArg, ir: &CodegenIR, config: &CodegenConfig) -> String {
    arg_to_cpp_type_ex(arg, ir, config, false)
}

/// Get C++ return type for a function
pub fn get_cpp_return_type(return_type: Option<&str>, ir: &CodegenIR) -> String {
    match return_type {
        None => "void".to_string(),
        Some(rt) => {
            let trimmed = rt.trim();

            // Handle pointer types: *const T, *mut T
            if trimmed.starts_with("*const ") {
                let inner = trimmed.strip_prefix("*const ").unwrap().trim();
                let c_inner = if is_primitive(inner) {
                    primitive_to_c(inner)
                } else {
                    format!("Az{}", inner)
                };
                return format!("const {}*", c_inner);
            }
            if trimmed.starts_with("*mut ") {
                let inner = trimmed.strip_prefix("*mut ").unwrap().trim();
                let c_inner = if is_primitive(inner) {
                    primitive_to_c(inner)
                } else {
                    format!("Az{}", inner)
                };
                return format!("{}*", c_inner);
            }

            if is_primitive(rt) {
                primitive_to_c(rt)
            } else if type_has_wrapper(rt, ir) {
                rt.to_string()
            } else {
                format!("Az{}", rt)
            }
        }
    }
}

/// Generate C++ function argument signature
pub fn generate_args_signature(
    args: &[FunctionArg],
    ir: &CodegenIR,
    config: &CodegenConfig,
    is_method: bool,
    class_name: &str,
) -> String {
    generate_args_signature_ex(args, ir, config, is_method, class_name, false)
}

/// Generate C++ argument signature with optional callback substitution
pub fn generate_args_signature_ex(
    args: &[FunctionArg],
    ir: &CodegenIR,
    config: &CodegenConfig,
    is_method: bool,
    class_name: &str,
    substitute_callbacks: bool,
) -> String {
    let mut result = Vec::new();

    for (i, arg) in args.iter().enumerate() {
        // Skip self parameter for methods
        if is_method && i == 0 && is_self_arg(arg, class_name) {
            continue;
        }

        let escaped_name = escape_cpp_keyword(&arg.name);
        let cpp_type = if is_array_ptr_arg(arg, args) {
            array_ptr_cpp_type(arg, config)
        } else {
            arg_to_cpp_type_ex(arg, ir, config, substitute_callbacks)
        };
        result.push(format!("{} {}", cpp_type, escaped_name));
    }

    result.join(", ")
}

/// The C++ type of an array-pointer argument (see [`is_array_ptr_arg`]):
/// the raw `const AzT*` / `const uint8_t*`, exactly as the C API declares it.
pub fn array_ptr_cpp_type(arg: &FunctionArg, config: &CodegenConfig) -> String {
    if is_primitive(&arg.type_name) {
        format!("const {}*", primitive_to_c(&arg.type_name))
    } else {
        format!("const {}*", config.apply_prefix(&arg.type_name))
    }
}

/// Generate C++ function call arguments
pub fn generate_call_args(
    args: &[FunctionArg],
    ir: &CodegenIR,
    config: &CodegenConfig,
    is_method: bool,
    class_name: &str,
) -> String {
    generate_call_args_ex(args, ir, config, is_method, class_name, false)
}

/// Is `arg` an OWNED value of the API's string class — the shape a
/// `std::string_view` overload can construct on the caller's behalf?
///
/// The class is identified by its IR category (`TypeCategory::String`, which
/// `IrBuilder` assigns from the api.json shape), never by its name: which
/// class is "the string" is api.json's decision, and a rename must not turn
/// the `std::string_view` overloads off silently.
///
/// A borrowed string argument (`&String`) is excluded: the overload builds a
/// temporary, and the temporary would die at the end of the full expression
/// while the callee kept the borrow.
pub fn is_owned_api_string_arg(arg: &FunctionArg, ir: &CodegenIR) -> bool {
    matches!(arg.ref_kind, ArgRefKind::Owned)
        && ir.find_struct(&arg.type_name).is_some_and(is_string_type)
}

/// Returns true when the function has at least one owned string-class argument
/// and is eligible for a `std::string_view` sibling overload (C++17+).
///
/// Trait-generated functions (`_deepCopy`, `_partialEq`, etc.) are excluded —
/// they aren't user-facing and don't get callback substitution either.
pub fn func_takes_string_arg(func: &FunctionDef, ir: &CodegenIR) -> bool {
    if !should_substitute_callbacks(func) {
        return false;
    }
    func.args.iter().enumerate().any(|(i, arg)| {
        if i == 0 && is_self_arg(arg, &func.class_name) {
            return false;
        }
        is_owned_api_string_arg(arg, ir)
    })
}

/// Generate the parameter list for a `std::string_view` overload — every
/// owned string-class argument becomes `std::string_view`; everything else
/// keeps its original C++ type.
pub fn generate_args_signature_sv_overload(
    args: &[FunctionArg],
    ir: &CodegenIR,
    config: &CodegenConfig,
    is_method: bool,
    class_name: &str,
    substitute_callbacks: bool,
) -> String {
    let mut result = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        if is_method && i == 0 && is_self_arg(arg, class_name) {
            continue;
        }
        let escaped_name = escape_cpp_keyword(&arg.name);
        let cpp_type = if is_owned_api_string_arg(arg, ir) {
            "std::string_view".to_string()
        } else if is_array_ptr_arg(arg, args) {
            array_ptr_cpp_type(arg, config)
        } else {
            arg_to_cpp_type_ex(arg, ir, config, substitute_callbacks)
        };
        result.push(format!("{} {}", cpp_type, escaped_name));
    }
    result.join(", ")
}

/// Generate the call-forwarding arguments for the `std::string_view` overload
/// body — wraps every string_view argument into the string wrapper class the
/// underlying overload declares (`String(sv)`), spelled from the argument's
/// own IR type so the emitter never has to know that class by name; every
/// other argument keeps its original call-arg shape.
pub fn generate_call_args_sv_overload(
    args: &[FunctionArg],
    ir: &CodegenIR,
    is_method: bool,
    class_name: &str,
) -> String {
    let mut result = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        if is_method && i == 0 && is_self_arg(arg, class_name) {
            continue;
        }
        let escaped_name = escape_cpp_keyword(&arg.name);
        if is_owned_api_string_arg(arg, ir) {
            result.push(format!("{}({})", arg.type_name, escaped_name));
        } else if is_array_ptr_arg(arg, args) {
            result.push(escaped_name);
        } else if type_has_wrapper(&arg.type_name, ir) {
            let is_pointer = matches!(
                arg.ref_kind,
                ArgRefKind::Ptr | ArgRefKind::PtrMut | ArgRefKind::Ref | ArgRefKind::RefMut
            );
            if is_pointer {
                result.push(escaped_name.to_string());
            } else {
                result.push(format!("std::move({})", escaped_name));
            }
        } else {
            result.push(escaped_name);
        }
    }
    result.join(", ")
}

/// Generate C++ function call arguments with optional callback substitution
pub fn generate_call_args_ex(
    args: &[FunctionArg],
    ir: &CodegenIR,
    config: &CodegenConfig,
    is_method: bool,
    class_name: &str,
    substitute_callbacks: bool,
) -> String {
    let mut result = Vec::new();

    for (i, arg) in args.iter().enumerate() {
        // Skip self parameter for methods
        if is_method && i == 0 && is_self_arg(arg, class_name) {
            continue;
        }

        let escaped_name = escape_cpp_keyword(&arg.name);

        // A callback-wrapper argument is exposed as the raw `...Type` fn-ptr in
        // the C++ signature (ergonomics), and every callback argument of an API
        // function has a raw fn-ptr C-ABI variant (lang_c's shadow API): pass
        // the pointer straight through.
        if substitute_callbacks && get_callback_typedef_name(&arg.type_name, ir).is_some() {
            result.push(escaped_name);
            continue;
        }

        if is_array_ptr_arg(arg, args) {
            result.push(escaped_name);
        } else if type_has_wrapper(&arg.type_name, ir) {
            let is_pointer = matches!(
                arg.ref_kind,
                ArgRefKind::Ptr | ArgRefKind::PtrMut | ArgRefKind::Ref | ArgRefKind::RefMut
            );
            if is_pointer {
                result.push(format!("{}.ptr()", escaped_name));
            } else {
                result.push(format!("{}.release()", escaped_name));
            }
        } else {
            result.push(escaped_name);
        }
    }

    result.join(", ")
}

// ============================================================================
// Header Generation Helpers
// ============================================================================

/// Generate header comment block
pub fn generate_header_comment(standard: CppStandard) -> String {
    let mut code = String::new();

    code.push_str(
        "// =============================================================================\r\n",
    );
    code.push_str(&format!(
        "// Azul C++{} API Wrapper\r\n",
        standard.version_number()
    ));
    code.push_str(
        "// =============================================================================\r\n",
    );
    code.push_str("//\r\n");
    code.push_str(&format!(
        "// Compile with: g++ {} -o myapp myapp.cpp -lazul\r\n",
        standard.standard_flag()
    ));
    code.push_str("//\r\n");
    code.push_str("// This header provides C++ wrapper classes for the Azul C API.\r\n");
    code.push_str("// All classes use RAII for memory management.\r\n");
    code.push_str("//\r\n");
    code.push_str("// NAMES\r\n");
    code.push_str("//   azul::Dom, azul::RefAny ...      owning wrapper classes\r\n");
    code.push_str("//   azul::Update::RefreshDom         the values of a C enum\r\n");
    code.push_str(
        "//   azul::EventFilter::hover(..)     the variant constructors of a tagged union,\r\n",
    );
    code.push_str("//   azul::EventFilter::Tag::Hover    and its discriminants\r\n");
    code.push_str(
        "//   azul::ffi::RefAny                the raw C type (AzRefAny), for callback \
         signatures\r\n",
    );
    code.push_str("//\r\n");
    code.push_str(&field_accessor_docs(standard));

    code
}

/// Generate version-specific feature documentation
pub fn generate_feature_docs(standard: CppStandard) -> String {
    let mut code = String::new();

    if standard.has_string_view() {
        code.push_str("// C++17+ FEATURES:\r\n");
        code.push_str("//   - String supports std::string_view constructor and conversion\r\n");
        code.push_str(
            "//   - Option types support toStdOptional() and std::optional conversion\r\n",
        );
        code.push_str("//   - [[nodiscard]] attributes for static constructors\r\n");
        code.push_str("//\r\n");
    }
    if standard.has_span() {
        code.push_str("// C++20+ FEATURES:\r\n");
        code.push_str(
            "//   - Vec types support toSpan() and std::span conversion for zero-copy access\r\n",
        );
        code.push_str("//\r\n");
    }
    if standard.has_expected() {
        code.push_str("// C++23 FEATURES:\r\n");
        code.push_str(
            "//   - Result types support toStdExpected() and std::expected conversion\r\n",
        );
        code.push_str("//\r\n");
    }

    code
}

/// Generate C++03 Colvin-Gibbons documentation
pub fn generate_cpp03_move_docs() -> String {
    let mut code = String::new();

    code.push_str("// C++03 MOVE EMULATION (Colvin-Gibbons Trick)\r\n");
    code.push_str("// ============================================\r\n");
    code.push_str("//\r\n");
    code.push_str(
        "// C++03 lacks move semantics, which normally prevents returning non-copyable\r\n",
    );
    code.push_str(
        "// RAII objects by value. This header uses the \"Colvin-Gibbons trick\" to work\r\n",
    );
    code.push_str("// around this limitation.\r\n");
    code.push_str("//\r\n");
    code.push_str("// How it works:\r\n");
    code.push_str("// - Each non-copyable class has a nested 'Proxy' struct\r\n");
    code.push_str(
        "// - When returning by value, the object converts to Proxy (releasing ownership)\r\n",
    );
    code.push_str("// - The receiving object constructs from Proxy (acquiring ownership)\r\n");
    code.push_str("// - Direct copy construction transfers ownership (like std::auto_ptr)\r\n");
    code.push_str("//\r\n");
    code.push_str("// WARNING: These objects CANNOT be safely stored in C++03 STL containers!\r\n");
    code.push_str("//\r\n");

    code
}

/// Generate include guards
pub fn generate_include_guards_begin(standard: CppStandard) -> String {
    format!(
        "#ifndef AZUL_CPP{}_HPP\r\n#define AZUL_CPP{}_HPP\r\n\r\n",
        standard.version_number(),
        standard.version_number()
    )
}

/// Generate include guards end
pub fn generate_include_guards_end(standard: CppStandard) -> String {
    format!("#endif // AZUL_CPP{}_HPP\r\n", standard.version_number())
}

/// Generate standard includes based on C++ version
pub fn generate_includes(standard: CppStandard) -> String {
    let mut code = String::new();

    // C header
    code.push_str("extern \"C\" {\r\n");
    code.push_str("#include \"azul.h\"\r\n");
    code.push_str("}\r\n\r\n");

    // Standard includes
    if standard.has_move_semantics() {
        code.push_str("#include <cstdint>\r\n");
        code.push_str("#include <cstddef>\r\n");
        code.push_str("#include <cstring>\r\n");
        code.push_str("#include <cstdlib>\r\n"); // std::abort in Option::value()
        code.push_str("#include <cstdio>\r\n"); // std::fprintf in the RefAny destructor guard
        code.push_str("#include <exception>\r\n"); // std::exception in the same guard
        code.push_str("#include <new>\r\n"); // placement new in RefAny::create
        code.push_str("#include <utility>\r\n");
        code.push_str("#include <stdexcept>\r\n");
        code.push_str("#include <string>\r\n");
        code.push_str("#include <vector>\r\n");
    } else {
        code.push_str("#include <stdint.h>\r\n");
        code.push_str("#include <stddef.h>\r\n");
        code.push_str("#include <string.h>\r\n");
        code.push_str("#include <stdlib.h>\r\n"); // abort in Option::value()
        code.push_str("#include <stdio.h>\r\n"); // fprintf(stderr) in the AZ_REFLECT guard
        code.push_str("#include <exception>\r\n"); // std::exception in the same guard
        code.push_str("#include <string>\r\n"); // String::str
    }

    if standard.has_optional() {
        code.push_str("#include <optional>\r\n");
    }
    if standard.has_variant() {
        code.push_str("#include <variant>\r\n");
    }
    if standard.has_move_semantics() {
        code.push_str("#include <type_traits>\r\n");
    }
    if standard >= CppStandard::Cpp20 {
        code.push_str("#include <concepts>\r\n");
    }
    if standard.has_span() {
        code.push_str("#include <span>\r\n");
    }
    if standard.has_string_view() {
        code.push_str("#include <string_view>\r\n");
    }
    if standard.has_expected() {
        // <expected> (C++23 library) may be absent even when the -std flag is
        // accepted; the toStdExpected()/operator std::expected members are
        // guarded by the same macro, so only pull the header when present.
        code.push_str(
            "#if defined(__has_include)\r\n#if __has_include(<expected>)\r\n#include \
             <expected>\r\n#endif\r\n#endif\r\n",
        );
    }
    if standard.has_std_function() {
        code.push_str("#include <functional>\r\n");
    }

    code.push_str("\r\n");

    code
}

/// Emit the `az_string_from_literal` helper. Used both by `AZ_REFLECT`
/// (C++03) and by the template-reflection helpers (C++11+), so it lives
/// outside `generate_reflect_macro` to be callable independently.
pub fn generate_az_string_from_literal_helper(standard: CppStandard) -> String {
    let mut code = String::new();
    code.push_str("// Helper to create AzString from string literal\r\n");
    if standard.has_move_semantics() {
        code.push_str("inline AzString az_string_from_literal(const char* s) {\r\n");
        code.push_str(
            "    return AzString_copyFromBytes(reinterpret_cast<const uint8_t*>(s), 0, \
             std::strlen(s));\r\n",
        );
        code.push_str("}\r\n\r\n");
    } else {
        code.push_str("inline AzString az_string_from_literal(const char* s) {\r\n");
        code.push_str("    return AzString_copyFromBytes((const uint8_t*)s, 0, strlen(s));\r\n");
        code.push_str("}\r\n\r\n");
    }
    code
}

// ============================================================================
// Exceptions must not cross back into Rust
// ============================================================================

/// The preprocessor condition under which a `try`/`catch` can be compiled at
/// all. `-fno-exceptions` (gcc/clang) and `/EHs-c-` (MSVC) are real build
/// configurations, and a `try` emitted into such a translation unit is a hard
/// error - so every guard these headers emit is bracketed by this and
/// degrades to the bare, unguarded call when exceptions are off (where
/// nothing can be thrown to begin with).
///
///   * `__cpp_exceptions` - the standard feature-test macro;
///   * `__EXCEPTIONS` - what gcc/clang defined before feature-test macros existed, which is the
///     C++03 toolchains this header still has to serve;
///   * `_CPPUNWIND` - MSVC's spelling.
pub const CPP_EXCEPTIONS_GUARD: &str =
    "defined(__cpp_exceptions) || defined(__EXCEPTIONS) || defined(_CPPUNWIND)";

/// The `catch` arms of a boundary guard, for a frame the C ABI calls into:
/// report and swallow, never rethrow.
///
/// WHY THERE IS NO `CallbackInfo` HERE
/// ----------------------------------
/// The Pascal/Python/managed bindings generate a trampoline per callback kind:
/// the C ABI enters emitter-written code, which unpacks the arguments, calls
/// the user's function and can therefore log through the `CallbackInfo` it is
/// holding. These headers generate no such trampoline - a C++ callback IS the
/// raw `AzCallbackType` function pointer the user wrote, handed straight to
/// the C API (`AzDom_withCallback(..., callback)`). The one frame the headers
/// do own on the far side of the ABI is the RefAny model's destructor, which
/// Rust's drop glue calls while dropping a value: there is no event being
/// dispatched and no `CallbackInfo` in scope, so stderr is the sink.
///
/// `fprintf(stderr, ...)` rather than `std::cerr`: the two write to the same
/// place, but `<iostream>` would drop an `ios_base::Init` object into every
/// translation unit that includes an azul header, and this guard's whole cost
/// budget is "nothing at all until a destructor actually throws". Neither
/// `fprintf` nor `what()` throws, so the handler cannot itself escape.
///
/// `indent` is the leading whitespace of the enclosing block; `line_end` is
/// the terminator (`"\r\n"` in a function, `" \\\r\n"` inside a macro body).
fn boundary_catch_arms(standard: CppStandard, what: &str, indent: &str, line_end: &str) -> String {
    let printf = if standard.has_move_semantics() {
        "std::fprintf"
    } else {
        "fprintf"
    };
    format!(
        "{i}}} catch (const std::exception& e) {{{le}{i}    {p}(stderr, \"azul: {w} raised: \
         %s\\n\", e.what());{le}{i}}} catch (...) {{{le}{i}    {p}(stderr, \"azul: {w} raised a \
         non-std exception\\n\");{le}{i}}}{le}",
        i = indent,
        le = line_end,
        p = printf,
        w = what
    )
}

/// Generate AZ_REFLECT macro for RTTI support
pub fn generate_reflect_macro(standard: CppStandard) -> String {
    let mut code = String::new();
    code.push_str(&generate_az_string_from_literal_helper(standard));

    code.push_str(
        "// =============================================================================\r\n",
    );
    code.push_str("// AZ_REFLECT Macro - Runtime Type Information for user types\r\n");
    code.push_str(
        "// =============================================================================\r\n\r\n",
    );

    // The C header (azul.h, included above) defines the C forms of these
    // macros (`AZ_REFLECT(S, destructor)`, `AZ_REFLECT_JSON(S, destructor,
    // toJson, fromJson)`): C++ runs `~S()` itself, so the C++ forms drop the
    // destructor argument. Undefine the C forms first - a silent redefinition
    // with a different arity is -Wmacro-redefined on clang/gcc and C4005 on MSVC.
    code.push_str("#undef AZ_REFLECT\r\n");
    code.push_str("#undef AZ_REFLECT_JSON\r\n");
    code.push_str("#undef AZ_REFLECT_FULL\r\n");
    code.push_str("#undef AZ_REFLECT_DESTRUCTOR\r\n\r\n");

    if standard.has_move_semantics() {
        // C++11+: the macro is a thin shim over the template members of
        // `azul::RefAny` (`create<T>`, `downcast_ref<T>`, `downcast_mut<T>`),
        // so a RefAny made by `S_upcast(model)` and one made by
        // `RefAny::create(model)` carry the SAME type id and destructor and
        // downcast interchangeably. The only thing the macro adds over
        // `RefAny::create` is the pair of JSON hooks (`AZ_REFLECT_JSON`),
        // which `create<T>` accepts as its two optional trailing arguments.
        code.push_str("// C++11+: AZ_REFLECT(S) / AZ_REFLECT_JSON(S, toJsonFn, fromJsonFn)\r\n");
        code.push_str("// emit S_upcast / S_downcast_ref / S_downcast_mut as thin shims over\r\n");
        code.push_str("// azul::RefAny::create<S> / downcast_ref<S> / downcast_mut<S>. Both\r\n");
        code.push_str(
            "// routes share one type id, so their RefAnys downcast interchangeably.\r\n",
        );
        code.push_str("// ~S() runs automatically when the last RefAny referencing S drops.\r\n");
        code.push_str("#define AZ_REFLECT(structName) \\\r\n");
        code.push_str("    AZ_REFLECT_FULL(structName, 0, 0)\r\n\r\n");
        code.push_str("#define AZ_REFLECT_JSON(structName, toJsonFn, fromJsonFn) \\\r\n");
        code.push_str(
            "    AZ_REFLECT_FULL(structName, reinterpret_cast<uintptr_t>(toJsonFn), \
             reinterpret_cast<uintptr_t>(fromJsonFn))\r\n\r\n",
        );
        code.push_str("#define AZ_REFLECT_FULL(structName, serializeFn, deserializeFn) \\\r\n");
        code.push_str(
            "    static inline azul::RefAny structName##_upcast(structName model) { \\\r\n",
        );
        code.push_str(
            "        return azul::RefAny::create<structName>(std::move(model), \
             static_cast<size_t>(serializeFn), static_cast<size_t>(deserializeFn)); \\\r\n",
        );
        code.push_str("    } \\\r\n");
        code.push_str(
            "    static inline structName const* structName##_downcast_ref(azul::RefAny& data) { \
             \\\r\n",
        );
        code.push_str("        return data.downcast_ref<structName>(); \\\r\n");
        code.push_str("    } \\\r\n");
        code.push_str(
            "    static inline structName* structName##_downcast_mut(azul::RefAny& data) { \\\r\n",
        );
        code.push_str("        return data.downcast_mut<structName>(); \\\r\n");
        code.push_str("    }\r\n\r\n");
    } else {
        // Destroy-in-place only: the pointer belongs to the Rust-side alloc,
        // which Rust deallocates itself after invoking this destructor - a
        // `delete` here would free the same pointer twice, across allocators.
        //
        // This is the ONE frame these headers own on the far side of the C
        // ABI (C++11+ reaches the same place through
        // `detail::type_destructor<T>`), so the guard lives here. C++03 has no
        // `noexcept` to fall back on, which makes it the dialect where a
        // throwing `~structName()` really would unwind into Rust's drop glue.
        //
        // It is a separate macro because a `#if` cannot live inside a
        // `#define` body: the exception-support test has to bracket the
        // DEFINITION, and doing that around all of AZ_REFLECT_FULL would mean
        // maintaining the whole macro twice.
        code.push_str(&format!("#if {}\r\n", CPP_EXCEPTIONS_GUARD));
        code.push_str("#define AZ_REFLECT_DESTRUCTOR(structName) \\\r\n");
        code.push_str("    static void structName##_destructor(void* ptr) { \\\r\n");
        code.push_str("        try { \\\r\n");
        code.push_str("            ((structName*)ptr)->~structName(); \\\r\n");
        code.push_str(&boundary_catch_arms(
            standard,
            "RefAny model destructor",
            "        ",
            " \\\r\n",
        ));
        code.push_str("    }\r\n");
        code.push_str("#else\r\n");
        code.push_str("#define AZ_REFLECT_DESTRUCTOR(structName) \\\r\n");
        code.push_str(
            "    static void structName##_destructor(void* ptr) { \
             ((structName*)ptr)->~structName(); }\r\n",
        );
        code.push_str("#endif\r\n\r\n");

        code.push_str("#define AZ_REFLECT(structName) \\\r\n");
        code.push_str("    AZ_REFLECT_FULL(structName, 0, 0)\r\n\r\n");
        code.push_str("#define AZ_REFLECT_JSON(structName, toJsonFn, fromJsonFn) \\\r\n");
        code.push_str(
            "    AZ_REFLECT_FULL(structName, (uintptr_t)(toJsonFn), \
             (uintptr_t)(fromJsonFn))\r\n\r\n",
        );
        code.push_str("#define AZ_REFLECT_FULL(structName, serializeFn, deserializeFn) \\\r\n");
        code.push_str("    static const uint64_t structName##_type_id_storage = 0; \\\r\n");
        code.push_str(
            "    static uint64_t structName##_type_id() { return \
             (uint64_t)(&structName##_type_id_storage); } \\\r\n",
        );
        code.push_str("    AZ_REFLECT_DESTRUCTOR(structName) \\\r\n");
        // C++03 has no alignas/placement-new-into-stack idiom, so the value is
        // staged on the heap; AzRefAny_newC memcpys the bytes into a Rust-side
        // allocation that takes over ownership of the bits, after which the
        // staging block is returned raw via ::operator delete (matching the
        // ::operator new inside `new`, WITHOUT running ~structName - the bits
        // are destroyed exactly once, in place, at last drop).
        code.push_str("    static azul::RefAny structName##_upcast(structName model) { \\\r\n");
        code.push_str("        structName* heap = new structName(model); \\\r\n");
        code.push_str("        AzGlVoidPtrConst ptr; ptr.ptr = heap; \\\r\n");
        code.push_str("        AzString name = az_string_from_literal(#structName); \\\r\n");
        code.push_str("        azul::RefAny result(AzRefAny_newC(ptr, sizeof(structName), \\\r\n");
        code.push_str(
            "            AZ_ALIGNOF(structName), structName##_type_id(), name, \
             structName##_destructor, serializeFn, deserializeFn)); \\\r\n",
        );
        code.push_str("        ::operator delete((void*)heap); \\\r\n");
        code.push_str("        return result; \\\r\n");
        code.push_str("    } \\\r\n");
        code.push_str(
            "    static structName const* structName##_downcast_ref(azul::RefAny& data) { \\\r\n",
        );
        code.push_str(
            "        if (!AzRefAny_isType(&data.inner(), structName##_type_id())) return 0; \\\r\n",
        );
        code.push_str(
            "        return (structName const*)(AzRefAny_getDataPtr(&data.inner())); \\\r\n",
        );
        code.push_str("    } \\\r\n");
        code.push_str(
            "    static structName* structName##_downcast_mut(azul::RefAny& data) { \\\r\n",
        );
        code.push_str(
            "        if (!AzRefAny_isType(&data.inner(), structName##_type_id())) return 0; \\\r\n",
        );
        code.push_str("        return (structName*)(AzRefAny_getDataPtr(&data.inner())); \\\r\n");
        code.push_str("    }\r\n\r\n");
    }

    code
}

/// Template-based reflection for C++11+ headers.
///
/// Emit the namespace-level scaffolding the `RefAny` template member
/// functions need: per-type tag holder, type-erased destructor, and (in
/// C++20+) the `ReflectableModel` concept that constrains them.
///
/// The actual user-facing API — `RefAny::create<T>(T)`,
/// `RefAny::type_id<T>()`, `refany.downcast_ref<T>()`,
/// `refany.downcast_mut<T>()` — is emitted inside the `RefAny` class body
/// itself (via `generate_refany_template_members`).
pub fn generate_template_reflection(standard: CppStandard) -> String {
    if !standard.has_move_semantics() {
        return String::new();
    }

    let mut code = String::new();
    code.push_str(
        "// =============================================================================\r\n",
    );
    code.push_str("// Template-based reflection scaffolding for RefAny::create<T> et al.\r\n");
    code.push_str(
        "// =============================================================================\r\n\r\n",
    );

    code.push_str("namespace detail {\r\n");
    code.push_str(
        "    // Per-type runtime tag, derived from the address of a template-instantiated\r\n",
    );
    code.push_str(
        "    // static. The address is unique per T and has program-lifetime storage.\r\n",
    );
    code.push_str("    template<class T>\r\n");
    code.push_str("    struct type_id_holder { static const uint64_t value; };\r\n");
    code.push_str("    template<class T>\r\n");
    code.push_str("    const uint64_t type_id_holder<T>::value = 0;\r\n\r\n");
    code.push_str("    // Destroy-in-place ONLY: `ptr` points into a Rust-side allocation\r\n");
    code.push_str("    // (AzRefAny_newC memcpys the model into its own alloc and deallocates\r\n");
    code.push_str("    // that alloc itself right after invoking this destructor). A `delete`\r\n");
    code.push_str("    // here would free the same pointer twice, across two allocators.\r\n");
    code.push_str("    //\r\n");
    code.push_str("    // This is the ONE frame these headers own on the far side of the C\r\n");
    code.push_str("    // ABI: Rust's drop glue holds this function pointer and calls it when\r\n");
    code.push_str("    // the last reference to the RefAny goes away. An exception leaving it\r\n");
    code.push_str("    // would unwind through Rust frames, which is undefined behaviour, so\r\n");
    code.push_str("    // it is caught, reported on stderr and swallowed. (`noexcept` stays:\r\n");
    code.push_str("    // it is the C signature's contract and the backstop if the guard is\r\n");
    code.push_str("    // compiled out.) A throwing destructor is a bug in the model type -\r\n");
    code.push_str("    // the point here is that it becomes a visible one, not a crash.\r\n");
    code.push_str("    template<class T>\r\n");
    code.push_str("    inline void type_destructor(void* ptr) noexcept {\r\n");
    code.push_str(&format!("#if {}\r\n", CPP_EXCEPTIONS_GUARD));
    code.push_str("        try {\r\n");
    code.push_str("            static_cast<T*>(ptr)->~T();\r\n");
    code.push_str(&boundary_catch_arms(
        standard,
        "RefAny model destructor",
        "        ",
        "\r\n",
    ));
    code.push_str("#else\r\n");
    code.push_str("        static_cast<T*>(ptr)->~T();\r\n");
    code.push_str("#endif\r\n");
    code.push_str("    }\r\n");
    code.push_str("} // namespace detail\r\n\r\n");

    if standard >= CppStandard::Cpp20 {
        code.push_str(
            "/// Structural concept: any object type T can be reflected as long as it is\r\n",
        );
        code.push_str(
            "/// destructible and isn't `RefAny` itself (wrapping a RefAny in a RefAny is\r\n",
        );
        code.push_str("/// not what anyone wants). No per-class registration needed.\r\n");
        code.push_str("template<class T>\r\n");
        code.push_str(
            "concept ReflectableModel = std::is_object_v<T> && std::is_destructible_v<T>\r\n",
        );
        code.push_str("    && !std::is_same_v<T, RefAny>;\r\n\r\n");
    }

    code
}

/// Emit the user-facing template member functions of `RefAny`:
/// - `RefAny::create<T>(T model) -> RefAny` (static factory)
/// - `RefAny::type_id<T>() -> uint64_t` (static, runtime tag)
/// - `refany.downcast_ref<T>() -> const T*` (instance)
/// - `refany.downcast_mut<T>() -> T*` (instance)
///
/// Injected inside the `RefAny` class body so the API surface reads like
/// any other wrapper class - no namespace-level free functions.
pub fn generate_refany_template_members(standard: CppStandard) -> String {
    if !standard.has_move_semantics() {
        return String::new();
    }
    let mut code = String::new();
    let template_intro = if standard >= CppStandard::Cpp20 {
        "    template<ReflectableModel T>"
    } else {
        "    template<class T>"
    };

    code.push_str("\r\n    // Template-based reflection - C++11+ replacement for AZ_REFLECT.\r\n");

    code.push_str(
        "    /// Per-type runtime tag - unique per T, stable across translation units.\r\n",
    );
    code.push_str(&format!("{}\r\n", template_intro));
    code.push_str("    static uint64_t type_id() noexcept {\r\n");
    code.push_str(
        "        return reinterpret_cast<uint64_t>(&detail::type_id_holder<T>::value);\r\n",
    );
    code.push_str("    }\r\n\r\n");

    if standard >= CppStandard::Cpp14 {
        code.push_str("    /// Variable-template shorthand for `type_id<T>()` (C++14+).\r\n");
        code.push_str(&format!("{}\r\n", template_intro));
        if standard >= CppStandard::Cpp17 {
            // C++17 inline variable template - definition can live in-class.
            code.push_str(
                "    static inline const uint64_t type_id_v = \
                 reinterpret_cast<uint64_t>(&detail::type_id_holder<T>::value);\r\n\r\n",
            );
        } else {
            // C++14: declaration in-class, definition out-of-class (emitted
            // by `generate_refany_type_id_v_definition` after the class
            // body closes).
            code.push_str("    static const uint64_t type_id_v;\r\n\r\n");
        }
    }

    code.push_str(
        "    /// Move T into a RefAny. The Rust-side equivalent of `RefAny::new(model)`.\r\n",
    );
    code.push_str("    ///\r\n");
    code.push_str(
        "    /// AzRefAny_newC memcpys the bytes into a Rust-side allocation that takes\r\n",
    );
    code.push_str(
        "    /// over ownership of the bits, so the temporary lives in stack storage\r\n",
    );
    code.push_str("    /// and is deliberately NOT destroyed here: destroy-in-place happens\r\n");
    code.push_str(
        "    /// exactly once, via detail::type_destructor<T> on the Rust-side buffer,\r\n",
    );
    code.push_str("    /// when the last reference drops.\r\n");
    code.push_str("    ///\r\n");
    code.push_str("    /// `serialize_fn` / `deserialize_fn` are the optional JSON hooks that\r\n");
    code.push_str("    /// AzRefAny_newC takes (function pointers cast to size_t, 0 = none);\r\n");
    code.push_str(
        "    /// AZ_REFLECT_JSON(S, toJson, fromJson) is the macro spelling of passing them.\r\n",
    );
    code.push_str(&format!("{}\r\n", template_intro));
    code.push_str(
        "    static RefAny create(T model, size_t serialize_fn = 0, size_t deserialize_fn = 0) \
         {\r\n",
    );
    code.push_str("        alignas(T) unsigned char storage_[sizeof(T)];\r\n");
    code.push_str("        T* tmp = ::new (static_cast<void*>(storage_)) T(std::move(model));\r\n");
    code.push_str("        AzGlVoidPtrConst ptr = { tmp, true };\r\n");
    code.push_str("        AzString name = az_string_from_literal(\"\");\r\n");
    code.push_str("        return RefAny(AzRefAny_newC(\r\n");
    code.push_str("            ptr,\r\n");
    code.push_str("            sizeof(T),\r\n");
    code.push_str("            alignof(T),\r\n");
    code.push_str("            RefAny::type_id<T>(),\r\n");
    code.push_str("            name,\r\n");
    code.push_str("            &detail::type_destructor<T>,\r\n");
    code.push_str("            serialize_fn,\r\n");
    code.push_str("            deserialize_fn\r\n");
    code.push_str("        ));\r\n");
    code.push_str("    }\r\n\r\n");

    code.push_str(
        "    /// Read-only borrow of the T inside this RefAny. nullptr on type mismatch.\r\n",
    );
    code.push_str(&format!("{}\r\n", template_intro));
    code.push_str("    const T* downcast_ref() const noexcept {\r\n");
    code.push_str(
        "        if (!AzRefAny_isType(&inner_, RefAny::type_id<T>())) return nullptr;\r\n",
    );
    code.push_str("        return static_cast<const T*>(AzRefAny_getDataPtr(&inner_));\r\n");
    code.push_str("    }\r\n\r\n");

    code.push_str(
        "    /// Mutable borrow of the T inside this RefAny. nullptr on type mismatch.\r\n",
    );
    code.push_str(&format!("{}\r\n", template_intro));
    code.push_str("    T* downcast_mut() noexcept {\r\n");
    code.push_str(
        "        if (!AzRefAny_isType(&inner_, RefAny::type_id<T>())) return nullptr;\r\n",
    );
    code.push_str(
        "        return static_cast<T*>(const_cast<void*>(AzRefAny_getDataPtr(&inner_)));\r\n",
    );
    code.push_str("    }\r\n");

    code
}

/// Emit the out-of-class definition for `RefAny::type_id_v` on C++14 (where
/// inline variable templates aren't supported).
pub fn generate_refany_type_id_v_definition(standard: CppStandard) -> String {
    if standard != CppStandard::Cpp14 {
        return String::new();
    }
    let mut code = String::new();
    code.push_str("template<class T>\r\n");
    code.push_str(
        "const uint64_t RefAny::type_id_v = \
         reinterpret_cast<uint64_t>(&detail::type_id_holder<T>::value);\r\n\r\n",
    );
    code
}

/// Emit free-function downcast helpers that operate directly on the C
/// struct `AzRefAny`, so callback bodies can call `azul::downcast_ref<T>(data)`
/// without first wrapping the parameter in the C++ `RefAny` class. The
/// callback parameter type is fixed to `AzRefAny` by the C function-pointer
/// typedef, so this is the cleanest in-body access pattern in C++.
///
/// Must be emitted INSIDE `namespace azul { ... }` after the
/// `detail::type_id_holder` template scaffolding (which it references) is in
/// scope.
pub fn generate_refany_freefn_downcasts(standard: CppStandard) -> String {
    if !standard.has_move_semantics() {
        return String::new();
    }
    let mut code = String::new();
    let template_intro = if standard >= CppStandard::Cpp20 {
        "template<ReflectableModel T>"
    } else {
        "template<class T>"
    };
    code.push_str("\r\n// Free-function downcast helpers. Operate directly on the C struct\r\n");
    code.push_str("// `AzRefAny` so callback bodies can write\r\n");
    code.push_str("//     auto* d = azul::downcast_ref<MyData>(data);\r\n");
    code.push_str("// The C function-pointer typedef fixes the parameter to `AzRefAny`,\r\n");
    code.push_str("// which has no methods of its own; these free templates fill the gap.\r\n");
    code.push_str("//\r\n");
    code.push_str("// NOTE: these helpers only READ - they do not manage ownership. The\r\n");
    code.push_str("// framework hands every callback an OWNED AzRefAny (a refcount+1\r\n");
    code.push_str("// clone), so adopt the parameter into azul::RefAny (whose destructor\r\n");
    code.push_str("// releases it) or call AzRefAny_delete(&data) before returning;\r\n");
    code.push_str("// otherwise one strong reference leaks per callback invocation.\r\n\r\n");
    code.push_str(&format!("{}\r\n", template_intro));
    code.push_str("inline const T* downcast_ref(const AzRefAny& data) noexcept {\r\n");
    code.push_str(
        "    const uint64_t tag = \
         reinterpret_cast<uint64_t>(&detail::type_id_holder<T>::value);\r\n",
    );
    code.push_str("    if (!AzRefAny_isType(&data, tag)) return nullptr;\r\n");
    code.push_str("    return static_cast<const T*>(AzRefAny_getDataPtr(&data));\r\n");
    code.push_str("}\r\n\r\n");
    code.push_str(&format!("{}\r\n", template_intro));
    code.push_str("inline T* downcast_mut(AzRefAny& data) noexcept {\r\n");
    code.push_str(
        "    const uint64_t tag = \
         reinterpret_cast<uint64_t>(&detail::type_id_holder<T>::value);\r\n",
    );
    code.push_str("    if (!AzRefAny_isType(&data, tag)) return nullptr;\r\n");
    code.push_str("    return static_cast<T*>(const_cast<void*>(AzRefAny_getDataPtr(&data)));\r\n");
    code.push_str("}\r\n");
    code
}

// ============================================================================
// Trait entry points for classes that get NO wrapper class
// ============================================================================

/// Every class the header emits a WRAPPER CLASS for, by the same predicates
/// the class-declaration loops use (`ir.structs` plus the synthesized
/// Option/Result wrappers, minus the categories `should_skip_class` drops and
/// the empty Copy structs that render as a plain typedef).
///
/// Returned by value as owned `String`s because the synthesized wrappers are
/// built on the fly and would not outlive a borrow.
pub fn classes_with_wrapper_class(ir: &CodegenIR) -> std::collections::BTreeSet<String> {
    let synthesized = synthesize_option_result_structs(ir);
    ir.structs
        .iter()
        .chain(synthesized.iter())
        .filter(|s| !should_skip_class(s) && !renders_as_type_alias(s))
        .map(|s| s.name.clone())
        .collect()
}

/// `Owned<T>`: the destructor for the owning C values that get no wrapper
/// class, and the one place `Az<X>_delete` is called for them.
///
/// WHY THIS EXISTS
/// ---------------
/// A wrapper class frees what it owns in its destructor. Two families of
/// owning types never get one:
///
///   * the tagged-union ENUMS - `CssProperty`, `AccessibilityAction`, `SvgPathElement`, ... - which
///     the header spells as a holder over the raw C union (a namespace cannot have a destructor);
///   * the monomorphized generic ALIASES (`ClipPathValue = CssPropertyValue<ClipPath>`), which are
///     an `ffi::` alias and nothing else.
///
/// libazul exports an `Az<X>_delete` for every one of them - 241 destructors
/// that no line of the C++ headers called, so every value a program built
/// (`CssProperty::text_color(...)`) and did not hand back to the API leaked.
///
/// THE SHAPE
/// ---------
///     Owned<ffi::CssProperty> prop(CssProperty::text_color(color));
///     dom.set_css_property(node, prop.release());  // API takes ownership
///     // ...or let it go out of scope: AzCssProperty_delete runs, once.
///
/// It is a scope guard and nothing else: non-copyable (a copy would free the
/// same value twice - the bug class `copies_of_owning_values_are_never_freed_twice`
/// is exactly this), and `release()` clears the flag so a released guard's
/// destructor does nothing. C++11 and later also move; C++03 keeps the copy
/// operations private and undefined, the only way to say "non-copyable" there.
///
/// The primary template is DECLARED and never defined, so `Owned<T>` for a
/// type libazul has no `_delete` for is a compile error instead of a guard
/// that silently frees nothing.
pub fn generate_owned_guards(
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) -> String {
    use std::collections::BTreeSet;

    let wrapped = classes_with_wrapper_class(ir);
    // A guard can only name a type the header can name. `ffi_alias_pairs` is
    // exactly that list (it is what `namespace ffi` aliases), so a generic
    // TEMPLATE - which has no C type at all, only its monomorphizations do -
    // can never leak in here.
    let has_c_type: BTreeSet<String> = ffi_alias_pairs(ir, config)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    // Classes whose `_delete` is libazul's own memory-management plumbing
    // (`*VecDestructor`, `InstantPtrCloneCallback`): they are never values a
    // program holds, so a guard for them would be noise, not API - and they
    // are the classes `api_functions()` itself calls internal.
    let internal = |class: &str| {
        ir.find_struct(class)
            .is_some_and(|s| matches!(s.category, TypeCategory::DestructorOrClone))
            || ir
                .find_enum(class)
                .is_some_and(|e| matches!(e.category, TypeCategory::DestructorOrClone))
    };

    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut guarded: Vec<(&str, &str)> = Vec::new();
    for f in ir
        .functions
        .iter()
        .filter(|f| matches!(f.kind, FunctionKind::Delete))
    {
        let class = f.class_name.as_str();
        if wrapped.contains(class)
            || internal(class)
            || !has_c_type.contains(class)
            || !config.should_include_type(class)
            || !seen.insert(class)
        {
            continue;
        }
        guarded.push((class, f.c_name.as_str()));
    }
    if guarded.is_empty() {
        return String::new();
    }

    let mut code = String::new();
    code.push_str(
        "// ---------------------------------------------------------------------------\r\n",
    );
    code.push_str("// Owned<T> - the destructor for the C values with no wrapper class\r\n");
    code.push_str("//\r\n");
    code.push_str("// A tagged union (`CssProperty::text_color(c)`) and a monomorphized\r\n");
    code.push_str("// generic alias (`ffi::ClipPathValue`) are raw C values here: the holder\r\n");
    code.push_str("// namespace has nowhere to hang a destructor, so libazul's `_delete` for\r\n");
    code.push_str("// them would never run. `Owned<T>` is that destructor, and nothing else:\r\n");
    code.push_str("//\r\n");
    code.push_str("//     Owned<ffi::CssProperty> prop(CssProperty::text_color(color));\r\n");
    code.push_str("//     dom.set_css_property(node, prop.release()); // API takes ownership\r\n");
    code.push_str("//     // ...or let it go out of scope and the value is freed, once.\r\n");
    code.push_str("//\r\n");
    code.push_str("// Non-copyable on purpose: two guards over one value would free it\r\n");
    code.push_str("// twice. `release()` hands the value on and disarms the guard.\r\n");
    code.push_str(
        "// ---------------------------------------------------------------------------\r\n\r\n",
    );
    code.push_str("// Declared, never defined: `Owned<T>` for a type libazul exports no\r\n");
    code.push_str("// `_delete` for is a link/compile error, not a guard that frees nothing.\r\n");
    code.push_str("template <typename T> struct Owned;\r\n\r\n");

    // One macro instead of ~14 repeated lines per type: 241 specializations
    // written out would add a megabyte to every one of the six headers, and
    // the body is identical for all of them - only the C type and its
    // `_delete` differ.
    let nx = if standard.has_noexcept() {
        " noexcept"
    } else {
        ""
    };
    code.push_str("#define AZUL_OWNED_TYPE(CType, DeleteFn) \\\r\n");
    code.push_str("    template <> struct Owned<CType> { \\\r\n");
    code.push_str(&format!(
        "        explicit Owned(CType v){} : value_(v), owned_(true) {{}} \\\r\n",
        nx
    ));
    code.push_str("        ~Owned() { if (owned_) DeleteFn(&value_); } \\\r\n");
    if standard.has_move_semantics() {
        code.push_str(&format!(
            "        Owned(Owned&& o){nx} : value_(o.value_), owned_(o.owned_) {{ o.owned_ = \
             false; }} \\\r\n",
            nx = nx
        ));
        code.push_str(&format!(
            "        Owned& operator=(Owned&& o){nx} {{ if (this != &o) {{ if (owned_) \
             DeleteFn(&value_); value_ = o.value_; owned_ = o.owned_; o.owned_ = false; }} return \
             *this; }} \\\r\n",
            nx = nx
        ));
        code.push_str("        Owned(const Owned&) = delete; \\\r\n");
        code.push_str("        Owned& operator=(const Owned&) = delete; \\\r\n");
    }
    code.push_str(&format!(
        "        const CType& get() const{} {{ return value_; }} \\\r\n",
        nx
    ));
    code.push_str(&format!(
        "        const CType* ptr() const{} {{ return &value_; }} \\\r\n",
        nx
    ));
    code.push_str(&format!(
        "        CType* ptr(){} {{ return &value_; }} \\\r\n",
        nx
    ));
    code.push_str(&format!(
        "        CType release(){} {{ owned_ = false; return value_; }} \\\r\n",
        nx
    ));
    code.push_str("    private: \\\r\n");
    code.push_str("        CType value_; \\\r\n");
    code.push_str("        bool owned_; \\\r\n");
    if !standard.has_move_semantics() {
        // C++03 has no `= delete`: declaring the copy operations private and
        // leaving them undefined is the idiom, and it makes a copy a
        // compile error at every call site outside the class.
        code.push_str("        Owned(const Owned&); \\\r\n");
        code.push_str("        Owned& operator=(const Owned&); \\\r\n");
    }
    code.push_str("    }\r\n\r\n");

    for (class, delete_fn) in guarded {
        code.push_str(&format!(
            "AZUL_OWNED_TYPE({}, {});\r\n",
            config.apply_prefix(class),
            delete_fn
        ));
    }
    code.push_str("\r\n");
    code
}

/// Free-function forms of the trait entry points, for the classes that never
/// get a wrapper class.
///
/// WHY THIS EXISTS
/// ---------------
/// The wrapper classes carry `partialEq` / `partialCmp` / `cmp` / `hash` /
/// `toDbgString` / `clone` / `default_` as member functions, so an api.json
/// `derive` on a struct is reachable. Enums are not wrapped: a fieldless enum
/// becomes `namespace AlertKind { inline constexpr AzAlertKind Info = ...; }`
/// over the raw C enum, and a tagged union becomes `using X = AzX;`. Neither
/// has anywhere to hang a method, so every derive declared by an enum — 2133
/// of them, a third of the C++ surface — was unreachable from C++ in EVERY
/// dialect, while libazul exported all of them.
///
/// THE SHAPE, AND WHY NOT `operator==`
/// -----------------------------------
/// These are named free functions in `namespace azul`, overloaded on the
/// argument type, and NOT operator overloads. Two reasons, both about the fact
/// that the types here are aliases of C types declared at GLOBAL scope:
///
///   * ADL for `a == b` where both operands are `::AzAlertKind` searches the global namespace, not
///     `azul`, so an `azul::operator==` would be found only by callers who wrote `using namespace
///     azul;`. A named call `azul::partialEq(a, b)` always resolves.
///   * For a FIELDLESS enum the built-in `==` / `<` already exist and mean the right thing (Rust
///     derives them on the discriminant too), so an overload would compete with the built-in
///     candidates for no gain. What is genuinely missing there is `toDbgString` (no way to get a
///     variant NAME without the ABI) and `default_`.
///
/// `defaultOf<T>()` is a template because `Default` takes no argument: plain
/// overloading cannot distinguish `default_()` for two different types.
///
/// Only entry points that EXIST are emitted — the walk is over `ir.functions`,
/// which `IrBuilder::build_trait_functions` populates from the api.json
/// `derive` list, so a class that does not declare `Hash` gets no `hash`
/// overload rather than one that calls a symbol libazul does not export.
pub fn generate_freefn_trait_helpers(
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) -> String {
    use std::collections::BTreeSet;

    // The complement of "has a wrapper class" is what needs free functions,
    // so the two can never both fire for one class.
    let wrapped = classes_with_wrapper_class(ir);

    // Group the trait entry points by class, in emission order.
    let mut by_class: Vec<(&str, Vec<&FunctionDef>)> = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for f in &ir.functions {
        // `is_trait_function()` covers Delete/PartialEq/PartialCmp/Cmp/Hash/
        // DebugToString but NOT DeepCopy or Default, which have their own
        // predicates because the class emitters turn them into ordinary static
        // methods (`clone()`, `default_()`). All three groups are asked for by
        // an api.json `derive`, so all three belong here.
        let is_capability = f.kind.is_trait_function()
            || f.kind.is_clone_method()
            || f.kind.is_default_constructor();
        if !is_capability {
            continue;
        }
        // `_delete` is not a capability any `derive` declares, and handing a
        // caller a free `delete` for a type they hold by value is a
        // double-free waiting to happen. These same classes reach their
        // destructor through the `Owned<T>` scope guard instead - see
        // `generate_owned_guards`.
        if matches!(f.kind, FunctionKind::Delete) {
            continue;
        }
        let class = f.class_name.as_str();
        if wrapped.contains(class) || !config.should_include_type(class) {
            continue;
        }
        if seen.insert(class) {
            by_class.push((class, Vec::new()));
        }
        if let Some(entry) = by_class.iter_mut().find(|(c, _)| *c == class) {
            entry.1.push(f);
        }
    }
    if by_class.is_empty() {
        return String::new();
    }

    let mut code = String::new();
    code.push_str(
        "// ---------------------------------------------------------------------------\r\n",
    );
    code.push_str("// Trait entry points for enums and tagged unions\r\n");
    code.push_str("//\r\n");
    code.push_str("// These types alias the raw C type and have no wrapper class to carry the\r\n");
    code.push_str("// methods, so the capabilities their api.json `derive` list declares are\r\n");
    code.push_str("// exposed as free functions overloaded on the argument type:\r\n");
    code.push_str("//\r\n");
    code.push_str("//     azul::partialEq(a, b)      azul::toDbgString(a)\r\n");
    code.push_str("//     azul::partialCmp(a, b)     azul::hash(a)\r\n");
    code.push_str("//     azul::cmp(a, b)            azul::clone(a)\r\n");
    code.push_str("//     azul::defaultOf<AzAlertKind>()\r\n");
    code.push_str("//\r\n");
    code.push_str("// partialCmp/cmp return the ABI ordering byte: 0 = Less, 1 = Equal,\r\n");
    code.push_str("// 2 = Greater (and 3 = unordered, from partialCmp only).\r\n");
    code.push_str(
        "// ---------------------------------------------------------------------------\r\n\r\n",
    );

    // Primary template for the argument-less `Default`.
    let mut needs_default_template = false;
    for (_, fns) in &by_class {
        if fns.iter().any(|f| matches!(f.kind, FunctionKind::Default)) {
            needs_default_template = true;
        }
    }
    if needs_default_template {
        code.push_str(
            "// Declared, never defined: only the explicit specializations below exist,\r\n",
        );
        code.push_str(
            "// so `defaultOf<T>()` for a type with no `Default` derive is a link-time\r\n",
        );
        code.push_str("// error rather than a silently wrong value.\r\n");
        code.push_str("template <typename T> T defaultOf();\r\n\r\n");
    }

    for (class, fns) in &by_class {
        let c_type = config.apply_prefix(class);
        code.push_str(&format!("// {}\r\n", class));
        for f in fns {
            let c_fn = &f.c_name;
            match f.kind {
                FunctionKind::PartialEq => code.push_str(&format!(
                    "inline bool partialEq(const {t}& a, const {t}& b) {{ return {f}(&a, &b); \
                     }}\r\n",
                    t = c_type,
                    f = c_fn
                )),
                FunctionKind::PartialCmp => code.push_str(&format!(
                    "inline uint8_t partialCmp(const {t}& a, const {t}& b) {{ return {f}(&a, &b); \
                     }}\r\n",
                    t = c_type,
                    f = c_fn
                )),
                FunctionKind::Cmp => code.push_str(&format!(
                    "inline uint8_t cmp(const {t}& a, const {t}& b) {{ return {f}(&a, &b); }}\r\n",
                    t = c_type,
                    f = c_fn
                )),
                FunctionKind::Hash => code.push_str(&format!(
                    "inline uint64_t hash(const {t}& a) {{ return {f}(&a); }}\r\n",
                    t = c_type,
                    f = c_fn
                )),
                FunctionKind::DeepCopy => code.push_str(&format!(
                    "inline {t} clone(const {t}& a) {{ return {f}(&a); }}\r\n",
                    t = c_type,
                    f = c_fn
                )),
                FunctionKind::DebugToString => {
                    // C++03's `String` is copy-with-ownership-transfer via the
                    // Colvin-Gibbons `Proxy`; C++11+ moves. Mirrors exactly what
                    // the wrapper classes' own `toDbgString` emits.
                    if standard.has_move_semantics() {
                        code.push_str(&format!(
                            "inline String toDbgString(const {t}& a) {{ return String({f}(&a)); \
                             }}\r\n",
                            t = c_type,
                            f = c_fn
                        ));
                    } else {
                        code.push_str(&format!(
                            "inline String toDbgString(const {t}& a) {{ String::Proxy \
                             _p({f}(&a)); return _p; }}\r\n",
                            t = c_type,
                            f = c_fn
                        ));
                    }
                }
                FunctionKind::Default => code.push_str(&format!(
                    "template <> inline {t} defaultOf<{t}>() {{ return {f}(); }}\r\n",
                    t = c_type,
                    f = c_fn
                )),
                _ => {}
            }
        }
        code.push_str("\r\n");
    }
    code
}

// ============================================================================
// Field accessors: `get_<field>()` / `set_<field>(v)` on the wrapper classes
// ============================================================================
//
// WHY THIS EXISTS
// ---------------
// A wrapper class holds its C struct privately; the only way to a field was
// `inner()`, a reference to the raw struct. Writing a heap-owning field
// through it leaked the old value (`opts.inner().window_state.title =
// AzString_fromUtf8(..)` never freed the old title), and copying one out of
// it aliased the parent's heap memory (`String t(opts.inner().title)` freed
// the title twice). The accessors below are the safe spelling:
//
//   - a getter returns an INDEPENDENT value: a scalar, a `std::string` decoded
//     from a String field (the field is not consumed), a deep copy through
//     `Az<T>_clone` for a heap-owning type (no `_clone` -> no getter, never a
//     shallow copy), a plain copy for a POD;
//   - a setter frees the field's old value (`Az<T>_delete`, only for a type
//     that has one), then MOVES the new value in - a wrapper argument is taken
//     by value and `release()`d, so its destructor does not free it again.
//
// Getters return copies, so a nested write is read-modify-write. In C++11
// and later every setter is `&`-qualified: `opts.get_window_state().set_title(
// "x")` - a write into a temporary that would silently go nowhere - does not
// compile. C++03 has no ref-qualifiers; its wrapper getters return a `const`
// copy instead, which a (non-const) setter cannot be called on either.
//
// An api.json method of the same name wins (`TextInputState::get_text()`);
// the field keeps its other accessor. Callback, callback-wrapper and RefAny
// fields are wired by the callback plumbing and get none; neither do pointer,
// array and generic fields.

/// How one field of a wrapper class is read and written.
enum CppFieldShape {
    /// A C scalar, read and written in place.
    Prim { c_ty: String },
    /// The String class: read as `std::string` (C++11+) or a deep-copied
    /// `String` (C++03), written as a moved-in `String`.
    Str {
        class: String,
        delete: String,
        clone: Option<String>,
    },
    /// A type with its own wrapper class.
    Wrapper {
        class: String,
        delete: Option<String>,
        clone: Option<String>,
        proxy03: bool,
    },
    /// A raw C value (unit enum, tagged union, typedef'd empty struct,
    /// monomorphized alias): typed by its C name, the same way the methods
    /// that take or return one spell it.
    Raw {
        c_ty: String,
        delete: Option<String>,
        clone: Option<String>,
    },
}

/// The C symbol of `class`'s function of `kind` (`Az<T>_delete`,
/// `Az<T>_clone`), when the IR exports one.
fn class_fn_of(ir: &CodegenIR, class: &str, kind: FunctionKind) -> Option<String> {
    ir.functions
        .iter()
        .find(|f| f.class_name == class && f.kind == kind)
        .map(|f| f.c_name.clone())
}

/// See [`crate::codegen::v2::field_access::is_callback_or_refany_field`].
fn is_callback_or_refany_field(t: &str, ir: &CodegenIR) -> bool {
    crate::codegen::v2::field_access::is_callback_or_refany_field(t, ir)
}

/// Does the wrapper class for `s` get field accessors at all? Only the
/// ordinary data classes: a String / Vec / Option / Result wrapper has its
/// own API over its representation (`setLen` on a Vec would be a footgun),
/// and a callback wrapper is set through the callback plumbing.
fn class_gets_field_accessors(s: &StructDef) -> bool {
    matches!(s.category, TypeCategory::Regular | TypeCategory::Recursive)
        && s.callback_wrapper_info.is_none()
        && s.generic_params.is_empty()
        && !should_skip_class(s)
        && !renders_as_type_alias(s)
}

fn cpp_field_shape(f: &FieldDef, ir: &CodegenIR, config: &CodegenConfig) -> Option<CppFieldShape> {
    if !f.is_public || f.ref_kind != FieldRefKind::Owned {
        return None;
    }
    let t = f.type_name.trim();
    if t.is_empty() || t.contains(|c: char| matches!(c, '<' | '[' | '*' | '&' | ' ')) {
        return None;
    }
    if is_primitive(t) {
        if matches!(t, "c_void" | "()") {
            return None;
        }
        return Some(CppFieldShape::Prim {
            c_ty: primitive_to_c(t),
        });
    }
    if !config.should_include_type(t) || is_callback_or_refany_field(t, ir) {
        return None;
    }
    let st = ir.find_struct(t);
    // A VecRef borrows the caller's buffer; Boxed is an internal heap pointer.
    if st.is_some_and(|s| {
        matches!(
            s.category,
            TypeCategory::VecRef | TypeCategory::Boxed | TypeCategory::GenericTemplate
        ) || !s.generic_params.is_empty()
    }) {
        return None;
    }
    let delete = class_fn_of(ir, t, FunctionKind::Delete);
    let clone = class_fn_of(ir, t, FunctionKind::DeepCopy);
    if st.is_some_and(|s| matches!(s.category, TypeCategory::String)) {
        return Some(CppFieldShape::Str {
            class: t.to_string(),
            delete: delete?,
            clone,
        });
    }
    if type_has_wrapper(t, ir) {
        // The wrapper's destructor calls `_delete` exactly when the type
        // needs one; never let the field setter disagree with it.
        let delete = delete.or_else(|| {
            st.filter(|s| needs_destructor(s))
                .map(|_| format!("{}_delete", config.apply_prefix(t)))
        });
        return Some(CppFieldShape::Wrapper {
            class: t.to_string(),
            delete,
            clone,
            proxy03: type_needs_proxy_for_cpp03(t, ir),
        });
    }
    let nameable = st.is_some()
        || ir.find_enum(t).is_some_and(|e| e.generic_params.is_empty())
        || ir.find_type_alias(t).is_some_and(|ta| {
            ta.monomorphized_def.is_some() || !(ta.target.contains('<') || ta.target.contains('>'))
        });
    if !nameable {
        return None;
    }
    Some(CppFieldShape::Raw {
        c_ty: config.apply_prefix(t),
        delete,
        clone,
    })
}

/// The member names a class already declares, which a field accessor must
/// not redeclare: its api.json functions plus the hand-written members.
fn class_member_names(class: &str, ir: &CodegenIR) -> std::collections::BTreeSet<String> {
    let mut names: std::collections::BTreeSet<String> = ir
        .functions
        .iter()
        .filter(|f| f.class_name == class && f.kind != FunctionKind::Delete)
        .map(|f| escape_method_name(&f.method_name))
        .collect();
    for n in ["inner", "ptr", "release", "clone"] {
        names.insert(n.to_string());
    }
    names
}

/// One accessor: its in-class declaration and its out-of-line definition.
struct CppAccessor {
    decl: String,
    def: String,
}

fn cpp_field_accessors(
    struct_def: &StructDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) -> Vec<CppAccessor> {
    let mut out = Vec::new();
    if !class_gets_field_accessors(struct_def) {
        return out;
    }
    let class = &struct_def.name;
    let taken = class_member_names(class, ir);
    let modern = standard.has_move_semantics();
    // `&`: a setter cannot be called on a temporary copy (C++11+).
    let ref_q = if modern { " &" } else { "" };
    let nodiscard = if standard >= CppStandard::Cpp17 {
        "[[nodiscard]] "
    } else {
        ""
    };

    for f in &struct_def.fields {
        let Some(shape) = cpp_field_shape(f, ir, config) else {
            continue;
        };
        let m = format!(
            "inner_.{}",
            super::super::lang_c::escape_cpp_keyword_for_c(&f.name)
        );
        let getter_name = format!("get_{}", f.name);
        let setter_name = format!("set_{}", f.name);

        // Getter: (return type, body lines). `None`: no safe getter.
        let getter: Option<(String, Vec<String>)> = match &shape {
            CppFieldShape::Prim { c_ty } => Some((c_ty.clone(), vec![format!("return {m};")])),
            CppFieldShape::Str { .. } if modern => Some((
                "std::string".to_string(),
                vec![format!(
                    "return {m}.vec.len ? std::string(reinterpret_cast<const char*>({m}.vec.ptr), \
                     {m}.vec.len) : std::string();"
                )],
            )),
            CppFieldShape::Str {
                class: sc,
                clone: Some(c),
                ..
            } => Some((
                format!("const {sc}"),
                vec![
                    format!("{sc}::Proxy _p({c}(&{m}));"),
                    "return _p;".to_string(),
                ],
            )),
            CppFieldShape::Str { clone: None, .. } => None,
            CppFieldShape::Wrapper {
                class: wc,
                delete,
                clone,
                proxy03,
            } => {
                let value = match (delete, clone) {
                    (None, _) => Some(m.clone()),
                    (Some(_), Some(c)) => Some(format!("{c}(&{m})")),
                    (Some(_), None) => None,
                };
                value.map(|v| {
                    if modern {
                        (wc.clone(), vec![format!("return {wc}({v});")])
                    } else if *proxy03 {
                        (
                            format!("const {wc}"),
                            vec![format!("{wc}::Proxy _p({v});"), "return _p;".to_string()],
                        )
                    } else {
                        (format!("const {wc}"), vec![format!("return {wc}({v});")])
                    }
                })
            }
            CppFieldShape::Raw {
                c_ty,
                delete,
                clone,
            } => match (delete, clone) {
                (None, _) => Some((c_ty.clone(), vec![format!("return {m};")])),
                (Some(_), Some(c)) => Some((c_ty.clone(), vec![format!("return {c}(&{m});")])),
                (Some(_), None) => None,
            },
        };

        // Setters: (parameter type, body lines).
        let release_old = |delete: &Option<String>, body: &mut Vec<String>| {
            if let Some(d) = delete {
                body.push(format!("{d}(&{m});"));
            }
        };
        let mut setters: Vec<(String, Vec<String>)> = Vec::new();
        match &shape {
            CppFieldShape::Prim { c_ty } => {
                setters.push((c_ty.clone(), vec![format!("{m} = value;")]));
            }
            CppFieldShape::Str {
                class: sc, delete, ..
            } => {
                setters.push((
                    sc.clone(),
                    vec![format!("{delete}(&{m});"), format!("{m} = value.release();")],
                ));
                if !modern {
                    // C++03's `String(const char*)` is explicit: spell the
                    // conversion the C++11 headers get implicitly.
                    setters.push((
                        "const char*".to_string(),
                        vec![format!("{setter_name}({sc}(value));")],
                    ));
                }
            }
            CppFieldShape::Wrapper {
                class: wc, delete, ..
            } => {
                let mut body = Vec::new();
                release_old(delete, &mut body);
                body.push(format!("{m} = value.release();"));
                setters.push((wc.clone(), body));
            }
            CppFieldShape::Raw { c_ty, delete, .. } => {
                let mut body = Vec::new();
                release_old(delete, &mut body);
                body.push(format!("{m} = value;"));
                setters.push((c_ty.clone(), body));
            }
        }

        let render_def = |sig: String, body: &[String]| -> String {
            let mut def = format!("inline {} {{\r\n", sig);
            for line in body {
                def.push_str(&format!("    {}\r\n", line));
            }
            def.push_str("}\r\n\r\n");
            def
        };

        if let Some((ret, body)) = getter {
            if !taken.contains(&getter_name) {
                out.push(CppAccessor {
                    decl: format!("    {nodiscard}{ret} {getter_name}() const;\r\n"),
                    def: render_def(format!("{ret} {class}::{getter_name}() const"), &body),
                });
            }
        }
        if !taken.contains(&setter_name) {
            for (param, body) in setters {
                out.push(CppAccessor {
                    decl: format!("    void {setter_name}({param} value){ref_q};\r\n"),
                    def: render_def(
                        format!("void {class}::{setter_name}({param} value){ref_q}"),
                        &body,
                    ),
                });
            }
        }
    }
    out
}

/// The in-class declarations of `struct_def`'s field accessors (empty when
/// the class gets none). See the section comment above.
pub fn generate_field_accessor_decls(
    struct_def: &StructDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) -> String {
    let accessors = cpp_field_accessors(struct_def, ir, config, standard);
    if accessors.is_empty() {
        return String::new();
    }
    let mut code = String::from(
        "\r\n    // Fields: get_<field>() returns a copy (deep for heap-owning fields),\r\n    \
         // set_<field>(v) frees the old value and takes ownership of v.\r\n",
    );
    for a in &accessors {
        code.push_str(&a.decl);
    }
    code
}

/// The out-of-line definitions of `struct_def`'s field accessors. Emitted
/// with the method implementations, after every class is complete (a getter
/// returns, and a setter takes, other wrapper classes by value).
pub fn generate_field_accessor_impls(
    struct_def: &StructDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
    standard: CppStandard,
) -> String {
    cpp_field_accessors(struct_def, ir, config, standard)
        .into_iter()
        .map(|a| a.def)
        .collect()
}

/// The FIELDS paragraph of the header comment: how to reach a field, and
/// that a nested field is read-modify-write.
fn field_accessor_docs(standard: CppStandard) -> String {
    let mv = |v: &str| {
        if standard.has_move_semantics() {
            format!("std::move({v})")
        } else {
            v.to_string()
        }
    };
    let lines = [
        "FIELDS".to_string(),
        "  x.get_<field>()   a copy: a scalar, a std::string for a String field".to_string(),
        "                    (a String in C++03), a deep copy of a heap-owning one".to_string(),
        "  x.set_<field>(v)  frees the old value, then takes ownership of v".to_string(),
        "  A getter returns a copy, so a nested field is read-modify-write:".to_string(),
        "      FullWindowState ws = opts.get_window_state();".to_string(),
        "      ws.set_title(\"My App\");".to_string(),
        "      WindowSize size = ws.get_size();".to_string(),
        "      LogicalSize dims = size.get_dimensions();".to_string(),
        "      dims.set_width(800);".to_string(),
        "      size.set_dimensions(dims);".to_string(),
        "      ws.set_size(size);".to_string(),
        format!("      opts.set_window_state({});", mv("ws")),
        "  Writing through a getter's copy (opts.get_window_state().set_title(..))".to_string(),
        "  does not compile: setters are lvalue-only (C++03: getters return const).".to_string(),
    ];
    let mut code = String::new();
    for l in lines {
        code.push_str(&format!("// {}\r\n", l));
    }
    code.push_str("//\r\n");
    code
}
