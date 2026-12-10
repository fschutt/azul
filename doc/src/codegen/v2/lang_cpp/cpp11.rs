//! C++11 Generator
//!
//! This generator produces C++11-compatible code with proper move semantics.
//! Key features:
//!
//! - Real move constructors and move assignment operators
//! - noexcept specifier
//! - enum class support
//! - std::function support
//! - Uses std::memset/std::strlen

use anyhow::Result;

use super::{
    super::{config::*, ir::*},
    common::*,
    CppDialect,
};

/// C++11/C++14 dialect generator
pub struct Cpp11Generator;

impl CppDialect for Cpp11Generator {
    fn standard(&self) -> CppStandard {
        CppStandard::Cpp11
    }

    fn generate(&self, ir: &CodegenIR, config: &CodegenConfig) -> Result<String> {
        let mut code = String::new();
        let std = self.standard();

        // Header comment
        code.push_str(&generate_header_comment(std));
        // The closing banner and its blank line, BUILT rather than written out: a
        // literal this wide gets wrapped by rustfmt (`format_strings = true`), and the
        // wrap used to land inside the CR-LF escape, emitting a bare backslash and an
        // `r` into every generated header (the bindings job failed on exactly that).
        code.push_str(&format!("// {}\r\n\r\n", "=".repeat(77)));

        // Include guards
        code.push_str(&generate_include_guards_begin(std));

        // Includes
        code.push_str(&generate_includes(std));

        // AZ_REFLECT / AZ_REFLECT_JSON macros: on C++11+ they are shims over
        // the RefAny template members (create<T> / downcast_ref<T> / ...).
        // (Also emits the `az_string_from_literal` helper RefAny::create uses.)
        code.push_str(&generate_reflect_macro(std));

        // Open namespace
        code.push_str("namespace azul {\r\n\r\n");

        // Synthesize struct entries for Option/Result tagged-union enums.
        let synthesized = synthesize_option_result_structs(ir);
        let sorted_structs = self.sort_types_by_dependencies(ir);
        let all_structs: Vec<&StructDef> = sorted_structs
            .iter()
            .copied()
            .chain(synthesized.iter())
            .collect();

        // Forward declarations
        code.push_str("// Forward declarations\r\n");
        for struct_def in &all_structs {
            if !config.should_include_type(&struct_def.name) {
                continue;
            }
            if should_skip_class(struct_def) || renders_as_type_alias(struct_def) {
                continue;
            }
            code.push_str(&format!("class {};\r\n", struct_def.name));
        }
        code.push_str("\r\n");

        // Non-prefixed aliases for the raw C callback fn-ptr typedefs. Must
        // precede the class declarations, whose method signatures use them.
        code.push_str(&generate_callback_typedef_aliases(ir, config, false));

        // namespace ffi: every C type under its unprefixed name.
        code.push_str(&generate_ffi_aliases(ir, config, false));

        // Template-reflection scaffolding (detail::type_id_holder /
        // detail::type_destructor). Must precede the class declarations
        // because RefAny's template members reference these names at parse
        // time (non-dependent lookup).
        code.push_str(&generate_template_reflection(std));

        // Free-function downcast helpers on AzRefAny.
        code.push_str(&generate_refany_freefn_downcasts(std));

        // Class declarations
        code.push_str("// Wrapper class declarations\r\n\r\n");
        for struct_def in &all_structs {
            if !config.should_include_type(&struct_def.name) {
                continue;
            }
            self.generate_class_declaration(&mut code, struct_def, ir, config);
        }

        // Enum holders: unit-enum constants and tagged-union discriminants +
        // variant constructors (Option/Result got real classes above).
        for enum_def in &ir.enums {
            generate_enum_wrapper_shared(&mut code, enum_def, ir, config, std);
        }

        // Method implementations
        code.push_str("// Method implementations\r\n");
        code.push_str(
            "// (Implemented after all classes are declared to avoid incomplete type \
             errors)\r\n\r\n",
        );

        for struct_def in &all_structs {
            if !config.should_include_type(&struct_def.name) {
                continue;
            }
            self.generate_method_implementations(&mut code, struct_def, ir, config);
        }

        // Close namespace
        // Trait entry points for the classes that got no wrapper class
        // (enums, tagged unions). See `generate_freefn_trait_helpers`.
        // `Owned<T>` first: it is the destructor those same classes lack.
        code.push_str(&generate_owned_guards(ir, config, std));
        code.push_str(&generate_freefn_trait_helpers(ir, config, std));

        code.push_str("} // namespace azul\r\n\r\n");

        // Include guards end
        code.push_str(&generate_include_guards_end(std));

        Ok(code)
    }

    fn generate_class_declaration(
        &self,
        code: &mut String,
        struct_def: &StructDef,
        ir: &CodegenIR,
        config: &CodegenConfig,
    ) {
        emit_class_declaration_cpp11_or_later(self, code, struct_def, ir, config);
    }

    fn generate_method_implementations(
        &self,
        code: &mut String,
        struct_def: &StructDef,
        ir: &CodegenIR,
        config: &CodegenConfig,
    ) {
        if should_skip_class(struct_def) || renders_as_type_alias(struct_def) {
            return;
        }

        let class_name = &struct_def.name;

        // Constructor implementations (including Default)
        for func in ir
            .functions
            .iter()
            .filter(|f| f.class_name == *class_name && is_constructor_or_default(f))
            .filter(|f| f.return_type.as_deref() == Some(class_name.as_str()))
        {
            let cpp_fn_name = escape_method_name(&func.method_name);
            let c_fn_name = &func.c_name;
            let substitute = should_substitute_callbacks(func);
            let cpp_args =
                generate_args_signature_ex(&func.args, ir, config, false, class_name, substitute);
            let call_args =
                generate_call_args_ex(&func.args, ir, config, false, class_name, substitute);

            code.push_str(&format!(
                "inline {} {}::{}({}) {{\r\n",
                class_name, class_name, cpp_fn_name, cpp_args
            ));
            code.push_str(&format!(
                "    return {}({}({}));\r\n",
                class_name, c_fn_name, call_args
            ));
            code.push_str("}\r\n\r\n");
        }

        // Factory methods (return Option/Result)
        for func in ir
            .functions
            .iter()
            .filter(|f| f.class_name == *class_name && is_constructor_or_default(f))
            .filter(|f| f.return_type.as_deref() != Some(class_name.as_str()))
        {
            let cpp_fn_name = escape_method_name(&func.method_name);
            let c_fn_name = &func.c_name;
            let cpp_return_type = get_cpp_return_type(func.return_type.as_deref(), ir);
            let substitute = should_substitute_callbacks(func);
            let cpp_args =
                generate_args_signature_ex(&func.args, ir, config, false, class_name, substitute);
            let call_args =
                generate_call_args_ex(&func.args, ir, config, false, class_name, substitute);

            code.push_str(&format!(
                "inline {} {}::{}({}) {{\r\n",
                cpp_return_type, class_name, cpp_fn_name, cpp_args
            ));
            let return_type_str = func.return_type.as_deref().unwrap_or("");
            if type_has_wrapper(return_type_str, ir) {
                code.push_str(&format!(
                    "    return {}({}({}));\r\n",
                    return_type_str, c_fn_name, call_args
                ));
            } else {
                code.push_str(&format!("    return {}({});\r\n", c_fn_name, call_args));
            }
            code.push_str("}\r\n\r\n");
        }

        // Instance methods
        for func in ir
            .functions
            .iter()
            .filter(|f| f.class_name == *class_name)
            // `is_constructor_or_default`, NOT `should_skip_method`: the
            // latter also drops every `is_trait_function()` kind, which is why
            // C++11 and C++14 alone shipped wrapper classes with no
            // `partialEq` / `partialCmp` / `cmp` / `hash` / `toDbgString` at
            // all while C++03/17/20/23 shipped all five. The api.json `derive`
            // list is the same in every dialect and libazul exports the same
            // entry points to all of them; there is nothing about C++11 that
            // makes them unavailable.
            .filter(|f| is_wrapper_method(f))
        {
            let cpp_fn_name = escape_method_name(&func.method_name);
            let c_fn_name = &func.c_name;
            let has_self = func_has_self(func);
            // A value-self (consuming) method hands inner_ to a C-ABI that takes
            // ownership of it; such a method must NOT be const (it relinquishes
            // ownership via release() below) -- otherwise `this`'s destructor
            // would double-free the already-consumed inner_ (e.g. the nested
            // DynamicSelectorVec inside a Button), crashing in its Drop.
            let self_is_value = has_self
                && func
                    .args
                    .first()
                    .map(|a| a.ref_kind == ArgRefKind::Owned)
                    .unwrap_or(false);
            let is_const = has_self
                && !self_is_value
                && (matches!(func.kind, FunctionKind::Method) || func.is_const);
            let const_suffix = if is_const { " const" } else { "" };
            let cpp_return_type = get_cpp_return_type(func.return_type.as_deref(), ir);
            let substitute = should_substitute_callbacks(func);
            let cpp_args =
                generate_args_signature_ex(&func.args, ir, config, true, class_name, substitute);
            let call_args =
                generate_call_args_ex(&func.args, ir, config, true, class_name, substitute);

            // Build full call args with self. A value-self method passes
            // release() (relinquish ownership: owned_=false / zero the source) so
            // the consumed inner_ is not double-freed; a by-ref method borrows.
            let full_call_args = if has_self {
                let self_arg = if self_is_value {
                    "release()"
                } else {
                    "&inner_"
                };
                if call_args.is_empty() {
                    self_arg.to_string()
                } else {
                    format!("{}, {}", self_arg, call_args)
                }
            } else {
                call_args.clone()
            };

            code.push_str(&format!(
                "inline {} {}::{}({}){} {{\r\n",
                cpp_return_type, class_name, cpp_fn_name, cpp_args, const_suffix
            ));

            if cpp_return_type == "void" {
                code.push_str(&format!("    {}({});\r\n", c_fn_name, full_call_args));
            } else {
                let return_type_str = func.return_type.as_deref().unwrap_or("");
                if type_has_wrapper(return_type_str, ir) {
                    code.push_str(&format!(
                        "    return {}({}({}));\r\n",
                        return_type_str, c_fn_name, full_call_args
                    ));
                } else {
                    code.push_str(&format!(
                        "    return {}({});\r\n",
                        c_fn_name, full_call_args
                    ));
                }
            }
            code.push_str("}\r\n\r\n");
        }

        code.push_str(&generate_field_accessor_impls(struct_def, ir, config, self.standard()));
        code.push_str(&generate_vec_from_std_vector_impl(struct_def, ir, config));
    }

    fn generate_destructor(
        &self,
        code: &mut String,
        class_name: &str,
        c_type_name: &str,
        needs_destructor: bool,
    ) {
        if needs_destructor {
            // Skip the delete on a moved-from / released wrapper.
            code.push_str(&format!(
                "    ~{}() {{ if (owned_) {}_delete(&inner_); }}\r\n",
                class_name, c_type_name
            ));
        } else {
            code.push_str(&format!("    ~{}() {{}}\r\n", class_name));
        }
    }

    fn generate_copy_move_semantics(
        &self,
        code: &mut String,
        class_name: &str,
        c_type_name: &str,
        is_copy: bool,
        needs_destructor: bool,
    ) {
        if is_copy {
            // Copy types get normal copy constructor and assignment
            code.push_str(&format!(
                "    {}(const {}& other) noexcept : inner_(other.inner_) {{}}\r\n",
                class_name, class_name
            ));
            code.push_str(&format!(
                "    {}& operator=(const {}& other) noexcept {{ inner_ = other.inner_; return \
                 *this; }}\r\n",
                class_name, class_name
            ));
        } else if needs_destructor {
            // Owning move: steal the value AND the ownership flag, leaving the
            // source inert (its destructor becomes a no-op — no delete-of-zero).
            code.push_str("\r\n");
            code.push_str(&format!(
                "    {}({}&& other) noexcept : inner_(other.inner_), owned_(other.owned_) {{\r\n",
                class_name, class_name
            ));
            code.push_str("        other.owned_ = false;\r\n");
            code.push_str("    }\r\n");

            code.push_str(&format!(
                "    {}& operator=({}&& other) noexcept {{\r\n",
                class_name, class_name
            ));
            code.push_str("        if (this != &other) {\r\n");
            code.push_str(&format!(
                "            if (owned_) {}_delete(&inner_);\r\n",
                c_type_name
            ));
            code.push_str("            inner_ = other.inner_;\r\n");
            code.push_str("            owned_ = other.owned_;\r\n");
            code.push_str("            other.owned_ = false;\r\n");
            code.push_str("        }\r\n");
            code.push_str("        return *this;\r\n");
            code.push_str("    }\r\n");
        } else {
            // No destructor: zeroing the moved-from source is sufficient.
            code.push_str("\r\n");
            code.push_str(&format!(
                "    {}({}&& other) noexcept : inner_(other.inner_) {{\r\n",
                class_name, class_name
            ));
            code.push_str("        other.inner_ = {};\r\n");
            code.push_str("    }\r\n");

            code.push_str(&format!(
                "    {}& operator=({}&& other) noexcept {{\r\n",
                class_name, class_name
            ));
            code.push_str("        if (this != &other) {\r\n");
            code.push_str("            inner_ = other.inner_;\r\n");
            code.push_str("            other.inner_ = {};\r\n");
            code.push_str("        }\r\n");
            code.push_str("        return *this;\r\n");
            code.push_str("    }\r\n");
        }
    }

    fn generate_vec_methods(
        &self,
        code: &mut String,
        struct_def: &StructDef,
        _config: &CodegenConfig,
    ) {
        let elem_type = match get_vec_element_type(struct_def) {
            Some(t) => t,
            None => return,
        };

        let c_elem_type = if is_primitive(&elem_type) {
            primitive_to_c(&elem_type)
        } else {
            format!("Az{}", elem_type)
        };

        code.push_str("\r\n    // Iterator support\r\n");
        code.push_str(&format!(
            "    const {}* begin() const {{ return inner_.ptr; }}\r\n",
            c_elem_type
        ));
        code.push_str(&format!(
            "    const {}* end() const {{ return inner_.ptr + inner_.len; }}\r\n",
            c_elem_type
        ));
        code.push_str(&format!(
            "    {}* begin() {{ return const_cast<{}*>(inner_.ptr); }}\r\n",
            c_elem_type, c_elem_type
        ));
        code.push_str(&format!(
            "    {}* end() {{ return const_cast<{}*>(inner_.ptr) + inner_.len; }}\r\n",
            c_elem_type, c_elem_type
        ));
        code.push_str("    size_t size() const { return inner_.len; }\r\n");
        code.push_str("    bool empty() const { return inner_.len == 0; }\r\n");
        code.push_str(&format!(
            "    const {}& operator[](size_t i) const {{ return inner_.ptr[i]; }}\r\n",
            c_elem_type
        ));
        code.push_str(&format!(
            "    {}& operator[](size_t i) {{ return const_cast<{}*>(inner_.ptr)[i]; }}\r\n",
            c_elem_type, c_elem_type
        ));

        // C++11: toStdVector
        code.push_str(&format!(
            "    std::vector<{}> toStdVector() const {{ return std::vector<{}>(begin(), end()); \
             }}\r\n",
            c_elem_type, c_elem_type
        ));
    }

    fn generate_string_methods(
        &self,
        code: &mut String,
        _struct_def: &StructDef,
        _config: &CodegenConfig,
    ) {
        code.push_str("\r\n    // String methods\r\n");
        code.push_str(
            "    String(const char* s) : inner_(AzString_copyFromBytes(reinterpret_cast<const \
             uint8_t*>(s), 0, std::strlen(s))) {}\r\n",
        );
        code.push_str(
            "    String(const std::string& s) : \
             inner_(AzString_copyFromBytes(reinterpret_cast<const uint8_t*>(s.c_str()), 0, \
             s.size())) {}\r\n",
        );
        code.push_str(
            "    const char* c_str() const { return reinterpret_cast<const \
             char*>(inner_.vec.ptr); }\r\n",
        );
        code.push_str("    size_t length() const { return inner_.vec.len; }\r\n");
        code.push_str(
            "    static std::string str(const AzString& s) { return std::string(reinterpret_cast<const \
             char*>(s.vec.ptr), s.vec.len); }\r\n",
        );
        code.push_str(
            "    std::string toStdString() const { return std::string(c_str(), length()); }\r\n",
        );
        code.push_str("    operator std::string() const { return toStdString(); }\r\n");
    }

    fn generate_option_methods(
        &self,
        code: &mut String,
        struct_def: &StructDef,
        ir: &CodegenIR,
        config: &CodegenConfig,
    ) {
        let c_type_name = config.apply_prefix(&struct_def.name);
        let inner_type =
            get_option_inner_type_ir(struct_def, ir).unwrap_or_else(|| "void".to_string());
        let c_inner_type = if is_primitive(&inner_type) {
            primitive_to_c(&inner_type)
        } else {
            format!("Az{}", inner_type)
        };

        code.push_str("\r\n    // Option methods\r\n");
        code.push_str(&format!(
            "    bool isSome() const {{ return inner_.Some.tag == {}_Tag_Some; }}\r\n",
            c_type_name
        ));
        code.push_str(&format!(
            "    bool isNone() const {{ return inner_.Some.tag == {}_Tag_None; }}\r\n",
            c_type_name
        ));
        code.push_str("    explicit operator bool() const { return isSome(); }\r\n");
        code.push_str(&format!(
            "    const {}& unwrap() const {{ return inner_.Some.payload; }}\r\n",
            c_inner_type
        ));
        code.push_str(&format!(
            "    {}& unwrap() {{ return inner_.Some.payload; }}\r\n",
            c_inner_type
        ));
        code.push_str(&format!(
            "    {} unwrapOr(const {}& def) const {{ return isSome() ? inner_.Some.payload : def; \
             }}\r\n",
            c_inner_type, c_inner_type
        ));
        emit_option_std_optional_aliases(code, &inner_type, &c_inner_type, ir, self.standard());
    }

    fn generate_result_methods(
        &self,
        code: &mut String,
        struct_def: &StructDef,
        ir: &CodegenIR,
        config: &CodegenConfig,
    ) {
        let c_type_name = config.apply_prefix(&struct_def.name);

        code.push_str("\r\n    // Result methods\r\n");
        code.push_str(&format!(
            "    bool isOk() const {{ return inner_.Ok.tag == {}_Tag_Ok; }}\r\n",
            c_type_name
        ));
        code.push_str(&format!(
            "    bool isErr() const {{ return inner_.Ok.tag == {}_Tag_Err; }}\r\n",
            c_type_name
        ));
        code.push_str("    explicit operator bool() const { return isOk(); }\r\n");
        emit_result_unwrap(code, &struct_def.name, ir, config, CppStandard::Cpp11);
    }
}

// ============================================================================
// Helper methods
// ============================================================================

impl Cpp11Generator {
    fn sort_types_by_dependencies<'a>(&self, ir: &'a CodegenIR) -> Vec<&'a StructDef> {
        let mut structs: Vec<&StructDef> = ir.structs.iter().collect();
        structs.sort_by_key(|s| s.sort_order);
        structs
    }

    fn generate_constructor_declarations(
        &self,
        code: &mut String,
        class_name: &str,
        ir: &CodegenIR,
        config: &CodegenConfig,
    ) {
        // True constructors (return Self)
        let constructors: Vec<_> = ir
            .functions
            .iter()
            .filter(|f| f.class_name == class_name && is_constructor_or_default(f))
            .filter(|f| f.return_type.as_deref() == Some(class_name))
            .collect();

        if !constructors.is_empty() {
            code.push_str("\r\n");
            for func in constructors {
                let cpp_fn_name = escape_method_name(&func.method_name);
                let substitute = should_substitute_callbacks(func);
                let cpp_args = generate_args_signature_ex(
                    &func.args, ir, config, false, class_name, substitute,
                );
                code.push_str(&format!(
                    "    static {} {}({});\r\n",
                    class_name, cpp_fn_name, cpp_args
                ));
            }
        }

        // Factory methods (return Option/Result)
        let factories: Vec<_> = ir
            .functions
            .iter()
            .filter(|f| f.class_name == class_name && is_constructor_or_default(f))
            .filter(|f| f.return_type.as_deref() != Some(class_name))
            .collect();

        for func in factories {
            let cpp_fn_name = escape_method_name(&func.method_name);
            let substitute = should_substitute_callbacks(func);
            let cpp_args =
                generate_args_signature_ex(&func.args, ir, config, false, class_name, substitute);
            let cpp_return_type = get_cpp_return_type(func.return_type.as_deref(), ir);
            code.push_str(&format!(
                "    static {} {}({});\r\n",
                cpp_return_type, cpp_fn_name, cpp_args
            ));
        }
    }

    fn generate_method_declarations(
        &self,
        code: &mut String,
        class_name: &str,
        ir: &CodegenIR,
        config: &CodegenConfig,
    ) {
        let methods: Vec<_> = ir
            .functions
            .iter()
            .filter(|f| f.class_name == class_name)
            .filter(|f| is_wrapper_method(f))
            .collect();

        if !methods.is_empty() {
            code.push_str("\r\n");
            for func in methods {
                let cpp_fn_name = escape_method_name(&func.method_name);
                let has_self = func_has_self(func);
                // value-self (consuming) methods are non-const (must match the
                // out-of-line impl, which calls the non-const release()).
                let self_is_value = has_self
                    && func
                        .args
                        .first()
                        .map(|a| a.ref_kind == ArgRefKind::Owned)
                        .unwrap_or(false);
                let is_const = has_self
                    && !self_is_value
                    && (matches!(func.kind, FunctionKind::Method) || func.is_const);
                let const_suffix = if is_const { " const" } else { "" };
                let static_prefix = if !has_self { "static " } else { "" };
                let cpp_return_type = get_cpp_return_type(func.return_type.as_deref(), ir);
                let substitute = should_substitute_callbacks(func);
                let cpp_args = generate_args_signature_ex(
                    &func.args, ir, config, true, class_name, substitute,
                );
                code.push_str(&format!(
                    "    {}{} {}({}){};\r\n",
                    static_prefix, cpp_return_type, cpp_fn_name, cpp_args, const_suffix
                ));
            }
        }
    }
}

/// Emit a wrapper-class declaration for C++11+ generators (cpp11, cpp14).
/// `gen.standard()` is consulted only for the RefAny template-member hook;
/// the rest of the body is standard-agnostic. The cpp17/20/23 generators
/// use a sibling helper in cpp20.rs (deducing-this etc.) instead.
pub fn emit_class_declaration_cpp11_or_later(
    gen: &(impl CppDialect + ?Sized),
    code: &mut String,
    struct_def: &StructDef,
    ir: &CodegenIR,
    config: &CodegenConfig,
) {
    if should_skip_class(struct_def) {
        return;
    }

    let class_name = &struct_def.name;
    let c_type_name = config.apply_prefix(class_name);
    let is_copy_type = is_copy(struct_def);
    let needs_dtor = needs_destructor(struct_def);

    if renders_as_type_alias(struct_def) {
        code.push_str(&format!("using {} = {};\r\n\r\n", class_name, c_type_name));
        return;
    }

    code.push_str(&format!("class {} {{\r\n", class_name));
    code.push_str("private:\r\n");
    code.push_str(&format!("    {} inner_;\r\n", c_type_name));
    // Ownership flag: a moved-from/released owning wrapper must not delete
    // again. `Az*_delete` is NOT safe on a zeroed struct (drops an invalid
    // value -> e.g. a zeroed BTreeMap segfaults), so the destructor checks
    // `owned_` rather than relying on delete-of-zero being a no-op.
    if needs_dtor {
        code.push_str("    bool owned_ = true;\r\n");
    }
    code.push_str("\r\n");

    if !is_copy_type {
        code.push_str(&format!(
            "    {}(const {}&) = delete;\r\n",
            class_name, class_name
        ));
        code.push_str(&format!(
            "    {}& operator=(const {}&) = delete;\r\n\r\n",
            class_name, class_name
        ));
    }

    code.push_str("public:\r\n");

    let ctor_explicit = if is_copy_type { "" } else { "explicit " };
    code.push_str(&format!(
        "    {}{}({} inner) noexcept : inner_(inner) {{}}\r\n",
        ctor_explicit, class_name, c_type_name
    ));

    gen.generate_copy_move_semantics(code, class_name, &c_type_name, is_copy_type, needs_dtor);
    gen.generate_destructor(code, class_name, &c_type_name, needs_dtor);

    Cpp11Generator.generate_constructor_declarations(code, class_name, ir, config);
    Cpp11Generator.generate_method_declarations(code, class_name, ir, config);

    code.push_str("\r\n");
    code.push_str(&format!(
        "    const {}& inner() const {{ return inner_; }}\r\n",
        c_type_name
    ));
    code.push_str(&format!(
        "    {}& inner() {{ return inner_; }}\r\n",
        c_type_name
    ));
    code.push_str(&format!(
        "    const {}* ptr() const {{ return &inner_; }}\r\n",
        c_type_name
    ));
    code.push_str(&format!(
        "    {}* ptr() {{ return &inner_; }}\r\n",
        c_type_name
    ));
    // `release()`/r-value conversion hand the raw value to a consuming C-ABI
    // function. Owning types relinquish ownership (dtor must NOT delete after);
    // non-owning types just return + zero the source.
    if needs_dtor {
        code.push_str(&format!(
            "    {} release() {{ owned_ = false; return inner_; }}\r\n",
            c_type_name
        ));
        code.push_str(&format!(
            "    operator {}() && noexcept {{ owned_ = false; return inner_; }}\r\n",
            c_type_name
        ));
    } else {
        code.push_str(&format!(
            "    {} release() {{ {} result = inner_; inner_ = {{}}; return result; }}\r\n",
            c_type_name, c_type_name
        ));
        code.push_str(&format!(
            "    operator {}() && noexcept {{ {} result = inner_; inner_ = {{}}; return result; \
             }}\r\n",
            c_type_name, c_type_name
        ));
    }

    code.push_str(&generate_field_accessor_decls(struct_def, ir, config, gen.standard()));

    if is_vec_type(struct_def) {
        gen.generate_vec_methods(code, struct_def, config);
    }
    code.push_str(&generate_vec_from_std_vector_decl(struct_def, ir, config));
    if is_string_type(struct_def) {
        gen.generate_string_methods(code, struct_def, config);
    }
    if is_option_type(struct_def) {
        gen.generate_option_methods(code, struct_def, ir, config);
    }
    if is_result_type(struct_def) {
        gen.generate_result_methods(code, struct_def, ir, config);
    }
    if matches!(struct_def.category, TypeCategory::RefAny) {
        code.push_str(&generate_refany_template_members(gen.standard()));
    }
    // api.json constants as `GlContextPtr::ACCUM_ALPHA_BITS`.
    code.push_str(&generate_class_constants(struct_def, ir, gen.standard()));

    code.push_str("};\r\n\r\n");
}
