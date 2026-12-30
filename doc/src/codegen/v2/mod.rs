//! Codegen v2 - Unified code generation architecture
//!
//! This module provides a clean, configuration-driven approach to code generation.
//! Instead of having separate generators with duplicated logic, we use:
//!
//! 1. **Intermediate Representation (IR)** - A unified model of all types and functions
//! 2. **CodegenConfig** - Configuration that describes what output to generate
//! 3. **CodeGenerator** - A single generator that produces output based on config
//!
//! # Architecture
//!
//! ```text
//! api.json
//!     │
//!     ▼
//! ┌─────────────────────────────────────────────────────────────┐
//! │                    Intermediate Representation (IR)         │
//! │                                                             │
//! │  StructsIR: Vec<StructDef>     - All types with metadata    │
//! │  FunctionsIR: Vec<FunctionDef> - ALL functions incl. traits │
//! │  TraitsIR: Vec<TraitImpl>      - Trait implementations      │
//! └─────────────────────────────────────────────────────────────┘
//!     │
//!     ▼
//! ┌─────────────────────────────────────────────────────────────┐
//! │                      CodegenConfig                          │
//! │                                                             │
//! │  target_lang: Rust | CHeader | CppHeader                    │
//! │  cabi_funcs: InternalBindings | ExternalBindings | None     │
//! │  structs: Prefixed | Unprefixed | None                      │
//! │  trait_impls: UsingDerive | UsingTransmute | UsingCAPI      │
//! └─────────────────────────────────────────────────────────────┘
//!     │
//!     ▼
//! ┌─────────────────────────────────────────────────────────────┐
//! │                      CodeGenerator                          │
//! │                                                             │
//! │  fn generate(ir: &IR, config: &CodegenConfig) -> String     │
//! └─────────────────────────────────────────────────────────────┘
//!     │
//!     ├──► dll_api.rs           (static DLL)
//!     ├──► dll_api_dynamic.rs   (dynamic linking)
//!     ├──► azul.h               (C header)
//!     ├──► azul.hpp             (C++ header)
//!     ├──► azul.rs              (public Rust API)
//!     └──► python_structs.rs    (Python extension structs - SEPARATE from C-API)
//! ```
//!
//! # Important Design Decision
//!
//! Python extension structs are generated **separately** from C-API structs.
//! This is because:
//! - Python uses PyO3 with `#[pyclass]` attributes
//! - Python needs different trait implementations (no C-ABI calls)
//! - Python has wrapper types for callbacks that C doesn't need
//! - Python skips certain types (recursive types, VecRef types)
//!
//! The Python generator uses its own `PythonConfig` that extends the base config
//! with Python-specific options.

pub mod abi_guard;
#[cfg(test)]
mod bug_classes;
#[cfg(test)]
#[path = "examples_test.rs"]
mod examples_test;
#[cfg(test)]
#[path = "lang_rust_clippy_test.rs"]
mod lang_rust_clippy_test;
#[cfg(test)]
#[path = "lang_rust_lints_test.rs"]
mod lang_rust_lints_test;
#[cfg(test)]
mod native_optionals;
#[cfg(test)]
#[path = "managed_calls_test.rs"]
mod managed_calls_test;
#[cfg(test)]
#[path = "native_lists_test.rs"]
mod native_lists_test;
#[cfg(test)]
#[path = "thread_safe_test.rs"]
mod thread_safe_test;
pub mod c_layout;
pub mod config;
pub mod field_access;
pub mod conformance;
pub mod field_access_classic;
pub mod generator;
pub mod ir;
pub mod inputs;
pub mod ir_builder;
pub mod lang_ada;
pub mod lang_algol68;
pub mod lang_c;
pub mod lang_cobol;
pub mod lang_cpp;
pub mod lang_csharp;
pub mod lang_fortran;
pub mod lang_freebasic;
pub mod lang_go;
pub mod lang_haskell;
pub mod lang_java; // declared before lang_kotlin (Kotlin re-exports Java helpers)
pub mod lang_kotlin;
pub mod lang_lisp;
pub mod lang_lua;
pub mod lang_nim;
pub mod lang_node;
pub mod lang_ocaml;
pub mod lang_odin;
pub mod lang_pascal;
pub mod lang_perl;
pub mod lang_php;
pub mod lang_php_ext;
pub mod lang_powershell;
pub mod lang_python;
pub mod lang_racket;
pub mod lang_red;
pub mod lang_reexports;
pub mod lang_ruby;
pub mod lang_rust;
pub mod lang_smalltalk;
pub mod lang_vb6;
pub mod lang_zig;
// Candidate archetype-A bindings (2026-07-06, genericity thesis) — C-ABI-direct
// emitters modeled on lang_odin (real C fn pointers, no host-invoker). Swift and
// V consume the generated azul.h layout; d/crystal/julia redeclare the ABI. Off
// the CI gate until their matrix rows go green cross-OS.
pub mod lang_crystal;
pub mod lang_d;
pub mod lang_julia;
pub mod lang_swift;
pub mod lang_v;
pub mod managed_host_invoker;
pub mod managed_lang_helpers;
pub mod library_search;
pub mod module_plan;
pub mod outputs;
pub mod raw_field_access;
pub mod run;
pub mod rust;
pub mod steps;
pub mod subset;
pub mod subset_cmd;
pub mod subset_codegen;
pub mod transmute_helpers; // New Rust generators (static/dynamic binding)

use std::path::Path;

use anyhow::Result;
pub use config::*;
pub use generator::*;
pub use ir::*;
pub use ir_builder::*;
pub use lang_reexports::generate_reexports;
pub use rust::{RustDynamicGenerator, RustStaticGenerator};

use crate::api::ApiData;

/// `s` with its first character upper-cased (`mouseEvent` -> `MouseEvent`,
/// `u32` -> `U32`): THE helper for every binding generator (Haskell, Swift,
/// D and Go each carried a copy).
#[must_use]
pub fn upper_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// `s` with its first character lower-cased (`LayoutCallback` ->
/// `layoutCallback`): the twin of [`upper_first`], THE helper for every
/// generator and checker (bug_classes, conformance, Haskell, Kotlin, Java,
/// C# and Node each carried a copy). Unicode lower-casing, identical to the
/// ASCII one for the ASCII names fed to it.
#[must_use]
pub fn lower_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

// ============================================================================
// Helper: Build IR from ApiData
// ============================================================================

fn build_ir_from_api(api_data: &ApiData) -> Result<CodegenIR> {
    let version_str = api_data
        .get_latest_version_str()
        .ok_or_else(|| anyhow::anyhow!("No versions found in api.json"))?;
    let version_data = api_data
        .get_version(version_str)
        .ok_or_else(|| anyhow::anyhow!("Version {} not found", version_str))?;

    let ir_builder = IRBuilder::new(version_data);
    let mut ir = ir_builder.build()?;
    ir.api_version = version_str.to_string();
    Ok(ir)
}

// ============================================================================
// String-returning generators (all configs return String, caller writes to file)
// ============================================================================

/// Generate DLL internal bindings API code as String
pub fn generate_dll_internal(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::dll_internal();
    CodeGenerator::generate(&ir, &config)
}

/// Generate DLL dynamic API code as String
pub fn generate_dll_dynamic(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::dll_dynamic();
    CodeGenerator::generate(&ir, &config)
}

/// Generate C header as String
pub fn generate_c_header(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::c_header();
    CodeGenerator::generate(&ir, &config)
}

/// Generate C++ header as String
pub fn generate_cpp_module_partition(api_data: &ApiData, standard: CppStandard) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::cpp_header(standard);
    Ok(lang_cpp::generate_module_partition(&ir, &config, standard))
}

pub fn generate_cpp_header(api_data: &ApiData, standard: CppStandard) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::cpp_header(standard);
    CodeGenerator::generate(&ir, &config)
}

/// Generate public Rust API as String
pub fn generate_rust_public_api(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::rust_public_api(&ir);
    CodeGenerator::generate(&ir, &config)
}

/// Generate Python extension as String
pub fn generate_python(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let python_config = PythonConfig::python_extension();
    lang_python::PythonGenerator.generate_python(&ir, &python_config)
}

/// Generate Pascal (FPC/Lazarus) bindings as String. Returns `azul.pas` source.
pub fn generate_pascal(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::c_header();
    lang_pascal::generate(&ir, &config)
}

/// Generate Zig bindings as String. Returns `azul.zig` source.
/// (Zig consumes the C header directly via `@cImport`; the generator only
/// emits idiomatic wrappers + a `build.zig`, available separately.)
pub fn generate_zig(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::c_header();
    lang_zig::generate(&ir, &config)
}

/// Generate Red/System (red-lang.org) bindings as String. Returns `azul.reds`.
pub fn generate_red(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::c_header();
    lang_red::generate(&ir, &config)
}

/// Generate Java (JNA) bindings as a multi-file String separated by
/// [`lang_java::FILE_MARKER`] / [`lang_java::END_MARKER`] headers.
pub fn generate_java(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::c_header();
    lang_java::generate(&ir, &config)
}

/// Generate Fortran (F2003 iso_c_binding) bindings as a multi-file String
/// separated by [`lang_fortran::FILE_MARKER`] / [`lang_fortran::END_MARKER`]
/// headers (one module per api.json module behind the `azul` facade, plus
/// the Makefile).
pub fn generate_fortran(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::c_header();
    lang_fortran::generate(&ir, &config)
}

/// Generate Algol 68 (a68g) bindings as String. Returns `azul.a68` source.
pub fn generate_algol68(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::c_header();
    lang_algol68::generate(&ir, &config)
}

/// Generate COBOL (GnuCOBOL) bindings as String. Returns `azul.cpy` copybook
/// source.
pub fn generate_cobol(api_data: &ApiData) -> Result<String> {
    let ir = build_ir_from_api(api_data)?;
    let config = CodegenConfig::c_header();
    lang_cobol::generate(&ir, &config)
}

// ============================================================================
// Legacy file-writing functions (for backwards compatibility)
// ============================================================================

/// Generate all output files using codegen v2 (writes to files)
///
/// This generates all standard code generation targets:
/// - DLL static API
/// - DLL dynamic API
/// - C header
/// - C++ header
/// - Public Rust API
/// - Python extension
pub fn generate_all_v2(api_data: &ApiData, project_root: &Path) -> Result<()> {
    generate_all_v2_with(api_data, project_root, &CodegenOptions::default())
}

/// [`generate_all_v2`] with the options of the command line (`codegen [all] [--only rust] [--out <dir>]`): the folder the files go
/// into, and whether it is the Rust group alone. A folder a full run must not replace is refused before the IR is built.
///
/// A run reads `api.json` from the project root through the [`inputs::InputLog`] of the run and lists it with its hash in the folder; a
/// full run hashes it, with the azul-doc binary, into the key it leaves there. `api_data` is the parsed form of the same file.
pub fn generate_all_v2_with(api_data: &ApiData, project_root: &Path, options: &CodegenOptions) -> Result<()> {
    options.check_folder(&options.dir(project_root)).map_err(anyhow::Error::msg)?;
    let mut inputs = inputs::InputLog::new(project_root);
    let api_path = project_root.join("api.json");
    if !api_path.exists() {
        anyhow::bail!("api.json not found at {}", api_path.display());
    }
    inputs.fingerprint_binary()?;
    let raw = inputs.read(&api_path)?;
    run::generate(api_data, Some(&raw), project_root, options, &inputs, std::time::Instant::now())?;
    Ok(())
}

