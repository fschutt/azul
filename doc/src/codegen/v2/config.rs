//! Configuration types for code generation
//!
//! This module defines the configuration structures that control
//! how code is generated for different targets.

use std::collections::BTreeSet;

// ============================================================================
// Target Language
// ============================================================================

/// Target programming language for code generation
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetLang {
    /// Rust source code
    Rust,
    /// C header file
    CHeader,
    /// C++ header file with specific standard
    CppHeader { standard: CppStandard },
    /// Python extension module (PyO3)
    Python,
}

/// C++ language standard version
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CppStandard {
    Cpp03,
    Cpp11,
    Cpp14,
    Cpp17,
    Cpp20,
    Cpp23,
}

impl CppStandard {
    /// Get all supported C++ versions
    pub fn all() -> &'static [CppStandard] {
        &[
            CppStandard::Cpp03,
            CppStandard::Cpp11,
            CppStandard::Cpp14,
            CppStandard::Cpp17,
            CppStandard::Cpp20,
            CppStandard::Cpp23,
        ]
    }

    /// Get the version number as a string (e.g., "03", "11")
    pub fn version_number(&self) -> &'static str {
        match self {
            CppStandard::Cpp03 => "03",
            CppStandard::Cpp11 => "11",
            CppStandard::Cpp14 => "14",
            CppStandard::Cpp17 => "17",
            CppStandard::Cpp20 => "20",
            CppStandard::Cpp23 => "23",
        }
    }

    /// Get the standard flag for the compiler (e.g., "-std=c++11")
    pub fn standard_flag(&self) -> &'static str {
        match self {
            CppStandard::Cpp03 => "-std=c++03",
            CppStandard::Cpp11 => "-std=c++11",
            CppStandard::Cpp14 => "-std=c++14",
            CppStandard::Cpp17 => "-std=c++17",
            CppStandard::Cpp20 => "-std=c++20",
            CppStandard::Cpp23 => "-std=c++23",
        }
    }

    /// Get the header filename for this version
    pub fn header_filename(&self) -> String {
        format!("azul{}.hpp", self.version_number())
    }

    /// Check if this version supports move semantics (C++11+)
    pub fn has_move_semantics(&self) -> bool {
        *self >= CppStandard::Cpp11
    }

    /// Check if this version supports noexcept (C++11+)
    pub fn has_noexcept(&self) -> bool {
        *self >= CppStandard::Cpp11
    }

    /// Check if this version supports std::optional (C++17+)
    pub fn has_optional(&self) -> bool {
        *self >= CppStandard::Cpp17
    }

    /// Check if this version supports std::variant (C++17+)
    pub fn has_variant(&self) -> bool {
        *self >= CppStandard::Cpp17
    }

    /// Check if this version supports std::span (C++20+)
    pub fn has_span(&self) -> bool {
        *self >= CppStandard::Cpp20
    }

    /// Check if this version supports [[nodiscard]] (C++17+)
    pub fn has_nodiscard(&self) -> bool {
        *self >= CppStandard::Cpp17
    }

    /// Check if this version supports std::string_view (C++17+)
    pub fn has_string_view(&self) -> bool {
        *self >= CppStandard::Cpp17
    }

    /// Check if this version supports std::expected (C++23)
    pub fn has_expected(&self) -> bool {
        *self >= CppStandard::Cpp23
    }

    /// Check if this version supports enum class (C++11+)
    pub fn has_enum_class(&self) -> bool {
        *self >= CppStandard::Cpp11
    }

    /// Check if this version supports std::function (C++11+)
    pub fn has_std_function(&self) -> bool {
        *self >= CppStandard::Cpp11
    }

    /// Check if this version supports constexpr (C++11+)
    pub fn has_constexpr(&self) -> bool {
        *self >= CppStandard::Cpp11
    }
}

// ============================================================================
// C-ABI Function Generation Mode
// ============================================================================

/// How to generate C-ABI functions
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CAbiFunctionMode {
    /// Generate function definitions with bodies (internal bindings)
    ///
    /// When `export_feature` is set, `#[no_mangle]` is gated behind a cfg_attr:
    /// ```rust,ignore
    /// #[cfg_attr(feature = "cabi_export", no_mangle)]
    /// pub extern "C" fn AzDom_new() -> AzDom {
    ///     unsafe { transmute(Dom::create_node()) }
    /// }
    /// ```
    /// Trait functions (Delete, DeepCopy, etc.) are also gated behind
    /// `#[cfg(feature = "...")]` since they're only needed for C/C++ FFI.
    InternalBindings {
        /// Feature flag name that controls `#[no_mangle]` via `cfg_attr`.
        /// Trait functions are gated behind `#[cfg(feature = "...")]`.
        export_feature: String,
    },

    /// Generate extern "C" declarations for dynamic linking
    ///
    /// ```rust,ignore
    /// extern "C" {
    ///     fn AzDom_new() -> AzDom;
    /// }
    /// ```
    ExternalBindings {
        /// Library name for #[link(name = "...")] attribute
        link_library: String,
    },

    /// Don't generate C-ABI functions at all
    /// Used for Python extension that calls Rust directly
    None,
}

// ============================================================================
// Struct/Enum Generation Mode
// ============================================================================

/// How to generate struct and enum definitions
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructMode {
    /// Generate with prefix: `pub struct AzDom { ... }`
    Prefixed,

    /// Generate without prefix: `pub struct Dom { ... }`
    Unprefixed,

    /// Generate prefixed internally, re-export unprefixed
    ///
    /// ```rust,ignore
    /// mod inner { pub struct AzDom { ... } }
    /// pub use inner::AzDom as Dom;
    /// ```
    PrefixedReexported,

    /// Don't generate struct definitions
    /// Used for files that only need function declarations
    None,
}

// ============================================================================
// Trait Implementation Mode
// ============================================================================

/// How to implement traits (Clone, Drop, PartialEq, etc.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TraitImplMode {
    /// Use #[derive(...)] macros
    ///
    /// ```rust,ignore
    /// #[derive(Clone, PartialEq, Hash)]
    /// pub struct AzDom { ... }
    /// ```
    UsingDerive,

    /// Implement by transmuting to external type
    ///
    /// ```rust,ignore
    /// impl Clone for AzDom {
    ///     fn clone(&self) -> Self {
    ///         unsafe { transmute((self as *const _ as *const ExternalType).clone()) }
    ///     }
    /// }
    /// ```
    UsingTransmute {
        /// Crate containing the external types (e.g., "azul_core")
        external_crate: String,
    },

    /// Implement by calling C-ABI functions
    ///
    /// ```rust,ignore
    /// impl Clone for AzDom {
    ///     fn clone(&self) -> Self { AzDom_deepCopy(self) }
    /// }
    /// ```
    UsingCAPI,

    /// Don't implement traits (C/C++ headers don't have traits)
    None,
}

// ============================================================================
// Main Configuration
// ============================================================================

/// Configuration for code generation output
///
/// This structure controls all aspects of code generation.
/// Different configurations produce different output files.
#[derive(Debug, Clone)]
pub struct CodegenConfig {
    /// Target language syntax
    pub target_lang: TargetLang,

    /// How to generate C-ABI functions
    pub cabi_functions: CAbiFunctionMode,

    /// How to generate struct/enum definitions
    pub struct_mode: StructMode,

    /// How to implement traits (Clone, Drop, PartialEq, etc.)
    pub trait_impl_mode: TraitImplMode,

    /// Type prefix (e.g., "Az", "Az1", "")
    pub type_prefix: String,

    /// Whether to wrap output in a module
    pub module_wrapper: Option<String>,

    /// Additional imports/includes to add at top
    pub imports: Vec<String>,

    /// Filter: only generate these types (None = all)
    pub type_filter: Option<BTreeSet<String>>,

    /// Filter: skip these types
    pub type_exclude: BTreeSet<String>,

    /// Indentation string (e.g., "    " for 4 spaces)
    pub indent: String,

    /// Whether to generate documentation comments
    pub generate_docs: bool,

    /// Whether callback typedefs should alias external types
    /// When true: `pub type AzLayoutCallbackType = azul_core::callbacks::LayoutCallbackType;`
    /// When false: Generate the function pointer signature
    pub callback_typedef_use_external: bool,

    /// Replace external crate paths (e.g., "azul_dll::" -> "crate::")
    /// Used when generating code inside a crate that refers to itself
    pub external_crate_replacement: Option<(String, String)>,

    /// Whether to generate test functions for the API
    /// When true, generates #[test] functions that verify type sizes,
    /// layout compatibility, and basic API functionality
    pub generate_tests: bool,

    /// Extra module declarations to add after the imports
    /// Used for including external modules like `pub mod desktop;`
    pub extra_module_declarations: Vec<String>,
}

/// The stem of the main library: `libazul.so`, `libazul.dylib`, `azul.dll`, the header `azul.h`, the Python module `azul`.
pub const MAIN_LIBRARY: &str = "azul";

impl CodegenConfig {
    /// The stem of the library the output of this configuration belongs to: the name a binding links (`#[link(name = ..)]`, the file
    /// `lib<stem>.so`), and from which the C header takes its guard and its export macro. [`MAIN_LIBRARY`] for the main library, and for
    /// a configuration that names no library to link.
    pub fn library_stem(&self) -> &str {
        match &self.cabi_functions {
            CAbiFunctionMode::ExternalBindings { link_library } => link_library,
            _ => MAIN_LIBRARY,
        }
    }

    /// The same configuration for the library `stem` (a subset library, `azlin_sync`). The C symbols keep the prefix `Az`, so a binding
    /// works with either library; only the name of the library changes.
    #[must_use]
    pub fn for_library(mut self, stem: &str) -> Self {
        if let CAbiFunctionMode::ExternalBindings { link_library } = &mut self.cabi_functions {
            *link_library = stem.to_string();
        }
        self
    }

    /// Transform an external path based on external_crate_replacement
    pub fn transform_external_path(&self, path: &str) -> String {
        // NOTE: `::wasm_stub` no longer appears anywhere in api.json. This
        // strip is kept because it is load-bearing for older api.json files
        // the tooling still reads, but it is a blanket rewrite: a module
        // genuinely named `wasm_stub` would be mangled by it. Narrow it to the
        // paths that actually carried the stub if that ever happens.
        let mut path_str = path.replace("::wasm_stub", "");
        if let Some((from, to)) = &self.external_crate_replacement {
            if path_str.starts_with(from.as_str()) {
                path_str = path_str.replacen(from.as_str(), to.as_str(), 1);
            }
        }
        path_str
    }

    /// Check if a type should be included based on filters
    pub fn should_include_type(&self, type_name: &str) -> bool {
        // Check exclusion list first
        if self.type_exclude.contains(type_name) {
            return false;
        }

        // Check inclusion filter
        match &self.type_filter {
            Some(filter) => filter.contains(type_name),
            None => true,
        }
    }

    /// Apply the type prefix to a name
    ///
    /// Does NOT prefix:
    /// - Primitive types (bool, u8, usize, etc.)
    /// - Types that already have the prefix
    /// - Types containing :: (fully qualified paths)
    /// - c_void
    pub fn apply_prefix(&self, name: &str) -> String {
        apply_prefix_to_type(name, &self.type_prefix)
    }
}

/// Apply prefix to a potentially complex type string
///
/// Handles:
/// - Simple types: `Foo` → `AzFoo`
/// - Pointers: `*const Foo` → `*const AzFoo`
/// - Mutable pointers: `*mut Foo` → `*mut AzFoo`
/// - References: `&Foo` → `&AzFoo`, `&mut Foo` → `&mut AzFoo`
/// - Arrays: `[Foo;2]` → `[AzFoo;2]`
/// - Primitives: `*const u8` → `*const u8` (not prefixed)
fn apply_prefix_to_type(name: &str, prefix: &str) -> String {
    let name = name.trim();

    // Empty prefix means no prefixing
    if prefix.is_empty() {
        return name.to_string();
    }

    // Don't prefix if already prefixed
    if name.starts_with(prefix) {
        return name.to_string();
    }

    // Handle pointer types: *const T, *mut T
    if let Some(rest) = name.strip_prefix("*const ") {
        let inner = apply_prefix_to_type(rest.trim(), prefix);
        return format!("*const {}", inner);
    }
    if let Some(rest) = name.strip_prefix("*mut ") {
        let inner = apply_prefix_to_type(rest.trim(), prefix);
        return format!("*mut {}", inner);
    }

    // Handle reference types: &T, &mut T
    if let Some(rest) = name.strip_prefix("&mut ") {
        let inner = apply_prefix_to_type(rest.trim(), prefix);
        return format!("&mut {}", inner);
    }
    if let Some(rest) = name.strip_prefix("&") {
        let inner = apply_prefix_to_type(rest.trim(), prefix);
        return format!("&{}", inner);
    }

    // Handle array types: [T;N]
    if name.starts_with('[') && name.ends_with(']') {
        let inner = &name[1..name.len() - 1];
        if let Some(semi_pos) = inner.rfind(';') {
            let element_type = inner[..semi_pos].trim();
            let size = inner[semi_pos + 1..].trim();
            let prefixed_element = apply_prefix_to_type(element_type, prefix);
            return format!("[{};{}]", prefixed_element, size);
        }
    }

    // Handle Option<T>, Vec<T>, etc.
    if name.starts_with("ManuallyDrop<Box<") {
        return name.to_string();
    }
    if let Some(angle_pos) = name.find('<') {
        if name.ends_with('>') {
            let outer = &name[..angle_pos];
            let inner = &name[angle_pos + 1..name.len() - 1];
            let prefixed_outer = if is_primitive_or_builtin(outer) {
                outer.to_string()
            } else {
                format!("{}{}", prefix, outer)
            };
            let prefixed_inner = apply_prefix_to_type(inner, prefix);
            return format!("{}<{}>", prefixed_outer, prefixed_inner);
        }
    }

    // Don't prefix primitives or fully qualified paths
    if is_primitive_or_builtin(name) {
        return name.to_string();
    }

    // Don't prefix fully qualified paths
    if name.contains("::") {
        return name.to_string();
    }

    // Simple type - apply prefix
    format!("{}{}", prefix, name)
}

/// Check if a type name is a Rust primitive or built-in that shouldn't be prefixed
fn is_primitive_or_builtin(name: &str) -> bool {
    // Single letter types are generics (T, U, V, etc.)
    if name.len() == 1
        && name
            .chars()
            .next()
            .map(|c| c.is_ascii_uppercase())
            .unwrap_or(false)
    {
        return true;
    }

    matches!(
        name,
        // Integer primitives
        "bool" | "i8" | "i16" | "i32" | "i64" | "i128" | "isize" |
        "u8" | "u16" | "u32" | "u64" | "u128" | "usize" |
        // Float primitives
        "f32" | "f64" |
        // Other primitives
        "char" | "()" |
        // C types (NOT String - that's a custom Azul type, not std::string::String)
        "c_void" | "c_int" | "c_uint" | "c_long" | "c_ulong" | "c_char" | "c_uchar"
    )
}

// ============================================================================
// Predefined Configurations
// ============================================================================

impl CodegenConfig {
    /// DLL internal bindings API (replaces old dll_static + dll_build)
    ///
    /// Generates types + C-ABI function bodies (via transmute) + trait impls.
    /// The `#[no_mangle]` attribute is gated behind `#[cfg_attr(feature = "cabi_export",
    /// no_mangle)]` so the same generated file works for both static linking and DLL export.
    ///
    /// Trait impls use `UsingCAPI` — they call the C-ABI wrapper functions
    /// (e.g. `AzDom_delete(self)`) instead of doing raw transmute. This ensures
    /// every operation goes through a named C-ABI function, which is critical for
    /// the web backend: remill traces the call graph and needs to see calls like
    /// `AzDom_addChild` to rewrite them as WASM imports into azul-mini.wasm.
    pub fn dll_internal() -> Self {
        Self {
            target_lang: TargetLang::Rust,
            cabi_functions: CAbiFunctionMode::InternalBindings {
                export_feature: "cabi_export".into(),
            },
            struct_mode: StructMode::Prefixed,
            trait_impl_mode: TraitImplMode::UsingCAPI,
            type_prefix: "Az".into(),
            module_wrapper: Some("dll".into()),
            imports: vec![
                "use core::ffi::c_void;".into(),
                "use core::ffi::c_int;".into(),
                "use core::mem::transmute;".into(),
                "use core::mem::ManuallyDrop;".into(),
                "use alloc::rc::Rc;".into(),
                "use alloc::boxed::Box;".into(),
                "use azul_core::icon::IconProviderInner;".into(),
                "use azul_core::prop_cache::CssPropertyCache;".into(),
                "use azul_core::gl::GlContextPtrInner;".into(),
                "use azul_layout::xml::svg::SvgMultiPolygonTessellation;".into(),
            ],
            type_filter: None,
            type_exclude: BTreeSet::new(),
            indent: "    ".into(),
            generate_docs: true,
            callback_typedef_use_external: false,
            // Replace azul_dll:: with crate:: since we're inside azul-dll
            external_crate_replacement: Some(("azul_dll::".into(), "crate::".into())),
            generate_tests: false,
            extra_module_declarations: vec![],
        }
    }

    /// DLL types only (for Python extension embedding)
    ///
    /// This generates ONLY type definitions, no C-API functions.
    /// Used by Python extension which needs the types but not the functions
    /// (functions are provided by dll_api.rs).
    pub fn dll_types_only() -> Self {
        Self {
            target_lang: TargetLang::Rust,
            cabi_functions: CAbiFunctionMode::None, // No functions!
            struct_mode: StructMode::Prefixed,
            trait_impl_mode: TraitImplMode::UsingTransmute {
                external_crate: "azul_core".into(),
            },
            type_prefix: "Az".into(),
            module_wrapper: Some("dll".into()),
            imports: vec![
                "use core::ffi::c_void;".into(),
                "use core::mem::transmute;".into(),
            ],
            type_filter: None,
            type_exclude: BTreeSet::new(),
            indent: "    ".into(),
            generate_docs: false, // Skip docs for embedded types
            callback_typedef_use_external: false,
            external_crate_replacement: Some(("azul_dll::".into(), "crate::".into())),
            generate_tests: false,
            extra_module_declarations: vec![],
        }
    }

    /// DLL dynamic linking API
    ///
    /// This is used when linking against a pre-compiled .dylib/.so/.dll.
    /// Functions are extern declarations, traits call C-ABI functions.
    pub fn dll_dynamic() -> Self {
        Self {
            target_lang: TargetLang::Rust,
            cabi_functions: CAbiFunctionMode::ExternalBindings {
                link_library: "azul".into(),
            },
            struct_mode: StructMode::Prefixed,
            trait_impl_mode: TraitImplMode::UsingCAPI,
            type_prefix: "Az".into(),
            module_wrapper: Some("dll".into()),
            imports: vec![
                "use core::ffi::c_void;".into(),
                "use core::ffi::c_int;".into(),
            ],
            type_filter: None,
            type_exclude: BTreeSet::new(),
            indent: "    ".into(),
            generate_docs: true,
            callback_typedef_use_external: false,
            external_crate_replacement: None,
            generate_tests: false,
            extra_module_declarations: vec![],
        }
    }

    /// C header file
    pub fn c_header() -> Self {
        Self {
            target_lang: TargetLang::CHeader,
            cabi_functions: CAbiFunctionMode::ExternalBindings {
                link_library: "azul".into(),
            },
            struct_mode: StructMode::Prefixed,
            trait_impl_mode: TraitImplMode::None,
            type_prefix: "Az".into(),
            module_wrapper: None,
            imports: vec![
                "#include <stdbool.h>".into(),
                "#include <stdint.h>".into(),
                "#include <stddef.h>".into(),
            ],
            type_filter: None,
            type_exclude: BTreeSet::new(),
            indent: "    ".into(),
            generate_docs: true,
            callback_typedef_use_external: false,
            external_crate_replacement: None,
            generate_tests: false,
            extra_module_declarations: vec![],
        }
    }

    /// C++ header file
    pub fn cpp_header(standard: CppStandard) -> Self {
        Self {
            target_lang: TargetLang::CppHeader { standard },
            cabi_functions: CAbiFunctionMode::ExternalBindings {
                link_library: "azul".into(),
            },
            struct_mode: StructMode::Prefixed,
            trait_impl_mode: TraitImplMode::None,
            type_prefix: "Az".into(),
            module_wrapper: None,
            imports: vec![
                "#include <cstdint>".into(),
                "#include <cstddef>".into(),
                "#include <cstdbool>".into(),
            ],
            type_filter: None,
            type_exclude: BTreeSet::new(),
            indent: "    ".into(),
            generate_docs: true,
            callback_typedef_use_external: false,
            external_crate_replacement: None,
            generate_tests: false,
            extra_module_declarations: vec![],
        }
    }

    /// Public Rust API (unprefixed, ergonomic)
    ///
    /// This generates a clean public API without Az prefixes: one standalone
    /// file that declares the C ABI and wraps it, for a consumer that links
    /// `libazul` and wants `Dom` rather than `AzDom`.
    ///
    /// WHY THIS IS `UsingCAPI` AND NOT `UsingDerive`
    /// ---------------------------------------------
    /// It used to be `UsingDerive` with `CAbiFunctionMode::None`, and that
    /// combination cannot work in either direction:
    ///
    ///   * `None` emits no `extern "C"` block, while `generate_impl_blocks` emits `pub fn new(..) {
    ///     unsafe { AzDom_new(..) } }` regardless. Every method body in the file called an
    ///     undeclared function.
    ///   * `UsingDerive` puts `#[derive(Clone)]` on the mirror, which requires every FIELD's mirror
    ///     to be `Clone` too. The owning leaves (`String`, `*Vec`, `RefAny`) get their `Clone` from
    ///     the ABI, not from a derive, so the cascade failed for ~400 types.
    ///
    /// `UsingCAPI` + `ExternalBindings` is the shape that is internally
    /// consistent — the same shape `dll_api_external.rs` uses — and it is what
    /// makes the api.json `derive` list reachable here at all: `Debug`,
    /// `PartialEq`, `PartialOrd`, `Ord`, `Hash` and `Default` become impls that
    /// call `Az{T}_toDbgString` / `_partialEq` / `_partialCmp` / `_cmp` /
    /// `_hash` / `_default`, all of which `libazul` already exports.
    ///
    /// Note that the C SYMBOLS stay `Az`-prefixed while the Rust TYPES are not;
    /// see `lang_rust::ABI_PREFIX`.
    pub fn rust_public_api(ir: &super::ir::CodegenIR) -> Self {
        // The GL scalar typedefs (`GLuint`, `GLfloat`, ...) are defined by
        // `azul_core::gl`, which the dll module re-exports wholesale, so the
        // generated Rust binding must not define them a second time. Derived
        // from each alias's external path rather than listed by name: a GL
        // typedef added to api.json tomorrow is excluded on its own instead of
        // colliding at build time. (The list this replaced still carried
        // `GLint64`, a name api.json has not had for a while.)
        const GL_MODULE: &str = "azul_core::gl::";
        let type_exclude: BTreeSet<String> = ir
            .type_aliases
            .iter()
            .filter(|a| a.external_path.as_deref().is_some_and(|p| p.starts_with(GL_MODULE)))
            .map(|a| a.name.clone())
            .collect();

        Self {
            target_lang: TargetLang::Rust,
            cabi_functions: CAbiFunctionMode::ExternalBindings {
                link_library: "azul".into(),
            },
            struct_mode: StructMode::Unprefixed,
            trait_impl_mode: TraitImplMode::UsingCAPI,
            type_prefix: "".into(),
            module_wrapper: None,
            imports: vec![
                "extern crate alloc;".into(),
                "use core::ffi::c_void;".into(),
                "use core::ffi::c_int;".into(),
            ],
            type_filter: None,
            type_exclude,
            indent: "    ".into(),
            generate_docs: true,
            callback_typedef_use_external: false,
            external_crate_replacement: None,
            generate_tests: false,
            extra_module_declarations: vec![],
        }
    }

    /// Memtest configuration (for testing the generated API)
    ///
    /// Similar to dll_internal but with generate_tests: true.
    /// Generates #[test] functions for type size/layout verification.
    /// Included via include!() in dll/src/lib.rs.
    pub fn memtest() -> Self {
        Self {
            target_lang: TargetLang::Rust,
            // memtest is include!d into the dll lib alongside dll_api_internal.rs,
            // which already #[no_mangle]-exports every C-ABI fn under `cabi_export`.
            // If memtest re-exported them too, `cargo test` (cabi_export on via the
            // default link-static) would hit "symbol `Az..._...` is already defined".
            // Gate memtest's fns on a NEVER-enabled feature so they stay plain `pub`
            // (callable by the generated layout #[test]s) but not #[no_mangle].
            cabi_functions: CAbiFunctionMode::InternalBindings {
                export_feature: "__memtest_no_export".into(),
            },
            struct_mode: StructMode::Prefixed,
            trait_impl_mode: TraitImplMode::UsingCAPI,
            type_prefix: "Az".into(),
            module_wrapper: Some("dll".into()),
            imports: vec![
                "use core::ffi::c_void;".into(),
                "use core::ffi::c_int;".into(),
                "use core::mem::transmute;".into(),
                "use core::mem::ManuallyDrop;".into(),
                "use alloc::rc::Rc;".into(),
                "use alloc::boxed::Box;".into(),
                "use azul_core::icon::IconProviderInner;".into(),
                "use azul_core::prop_cache::CssPropertyCache;".into(),
                "use azul_core::gl::GlContextPtrInner;".into(),
                // memtest exercises SvgMultiPolygon::tessellate_fill/stroke, which
                // are trait methods — the trait must be in scope (as dll_internal does).
                "use azul_layout::xml::svg::SvgMultiPolygonTessellation;".into(),
            ],
            type_filter: None,
            type_exclude: BTreeSet::new(),
            indent: "    ".into(),
            generate_docs: false, // Skip docs for test code
            callback_typedef_use_external: false,
            // Replace azul_dll:: with crate:: since included in azul-dll
            external_crate_replacement: Some(("azul_dll::".into(), "crate::".into())),
            generate_tests: true, // Generate #[test] functions!
            extra_module_declarations: vec![],
        }
    }
}

// ============================================================================
// Python-specific Configuration
// ============================================================================

/// Extended configuration for Python code generation
///
/// Python requires additional configuration beyond the base CodegenConfig
/// because it has unique requirements:
/// - PyO3 attributes (#[pyclass], #[pymethods])
/// - Callback trampolines for Python→Rust calls
/// - Type exclusions (recursive types, VecRef types)
/// - Wrapper types for RefAny
///
/// **Important**: Python structs are generated SEPARATELY from C-API structs.
/// They do not share the same generated file.
#[derive(Debug, Clone)]
pub struct PythonConfig {
    /// Base code generation config
    pub base: CodegenConfig,

    /// Generate #[pyclass] attributes
    pub generate_pyclass: bool,

    /// Generate #[pymethods] impl blocks
    pub generate_pymethods: bool,

    /// Types to skip in Python (recursive types, etc.)
    pub skip_types: BTreeSet<String>,

    /// The name of the Python module (`PyInit_<module>`, `module = "<module>"` on every class): [`MAIN_LIBRARY`], or the stem of a
    /// subset library.
    pub module: String,
}

impl Default for PythonConfig {
    fn default() -> Self {
        Self::python_extension()
    }
}

impl PythonConfig {
    /// Python extension structs
    ///
    /// Output: target/codegen/python_structs.rs (SEPARATE from C-API)
    ///
    /// These structs are used by the Python extension module.
    /// They have:
    /// - #[pyclass] attributes
    /// - Clone/Drop via transmute (no C-ABI calls)
    /// - Python-specific type filtering
    pub fn python_extension() -> Self {
        let skip_types: BTreeSet<String> = BTreeSet::new();

        Self {
            base: CodegenConfig {
                target_lang: TargetLang::Python,
                cabi_functions: CAbiFunctionMode::None, // Python calls Rust directly
                struct_mode: StructMode::Prefixed,
                trait_impl_mode: TraitImplMode::UsingTransmute {
                    external_crate: "azul_core".into(),
                },
                type_prefix: "Az".into(),
                module_wrapper: Some("python_api".into()),
                imports: vec![
                    "use pyo3::prelude::*;".into(),
                    "use core::ffi::c_void;".into(),
                    "use core::mem::transmute;".into(),
                ],
                type_filter: None,
                type_exclude: BTreeSet::new(),
                indent: "    ".into(),
                generate_docs: true,
                callback_typedef_use_external: true, // Use external callback types
                external_crate_replacement: None,
                generate_tests: false,
                extra_module_declarations: vec![],
            },
            generate_pyclass: true,
            generate_pymethods: true,
            skip_types,
            module: MAIN_LIBRARY.to_string(),
        }
    }

    /// The same configuration for the Python module `module` (the stem of a subset library).
    #[must_use]
    pub fn for_module(mut self, module: &str) -> Self {
        self.module = module.to_string();
        self
    }
}
