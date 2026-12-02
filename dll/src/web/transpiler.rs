//! Transpiler trait and stub fallback for the x86-64 -> WASM lifting pipeline.
//!
//! Callers pass `(fn_name, fn_addr, fn_size)` and receive [`WasmModule`] bytes, keeping lifting
//! decoupled from the web event loop and orchestrator:
//! - [`StubTranspiler`]: default pure-Rust fallback; returns errors so callbacks execute server-side.
//! - `RemillTranspiler` (`transpiler_remill.rs`, behind `web-transpiler`): lifts x86-64 -> LLVM IR -> WASM.

use super::lift_settings::WebLiftSettings;

/// Error returned when a function cannot be transpiled.
#[derive(Debug, Clone)]
pub struct TranspileError {
    pub fn_name: String,
    pub reason: String,
}

impl std::fmt::Display for TranspileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot transpile '{}': {}", self.fn_name, self.reason)
    }
}

/// A lifted WASM module (bytes + metadata).
#[derive(Debug, Clone, Default)]
pub struct WasmModule {
    /// The raw WASM binary bytes.
    pub bytes: Vec<u8>,
    /// Content hash for cache-busting URLs.
    pub content_hash: String,
    /// Functions exported by this module.
    pub exports: Vec<String>,
    /// Functions imported from azul-mini.wasm.
    pub imports_from_mini: Vec<String>,
    /// Canonical addresses of [`FnClass::BoundaryImport`] dependencies surfaced during lifting.
    ///
    /// Empty in bundled mode; otherwise unioned by the web orchestrator to lift boundary shards.
    pub used_boundaries: Vec<usize>,
}

/// Trait for transpiling native functions to WASM.
///
/// Implemented by `StubTranspiler` (returns errors for server-side fallback) and `RemillTranspiler`
/// (lifts x86-64 -> LLVM IR -> WASM).
pub trait Transpiler {
    /// Lift a single function from the running binary into a WASM module.
    ///
    /// - `fn_name`: symbol name (e.g., `"on_click"`, `"AzDom_addChild"`)
    /// - `fn_addr`: address in the running process
    /// - `fn_size`: estimated byte size (from `dladdr` or DWARF)
    /// - `kind`: callback-typedef tag from `api.json` driving wrapper PCS synthesis (including
    ///   X8 hidden destination buffers for `>16B` aggregate returns like `AzDom`)
    fn lift_function(
        &self,
        fn_name: &str,
        fn_addr: usize,
        fn_size: usize,
        kind: &str,
    ) -> Result<WasmModule, TranspileError>;

    /// Lift multiple framework functions and link them into `azul-mini.wasm`.
    fn lift_and_link_framework(
        &self,
        functions: &[(String, usize, usize)], // (name, addr, size)
    ) -> Result<WasmModule, TranspileError>;

    /// Lift the eventloop's `AzStartup_*` functions from libazul and link them into `azul-mini.wasm`,
    /// exporting every `name` with its per-symbol wrapper signature.
    fn lift_and_link_eventloop(
        &self,
        symbols: &[(String, usize, usize)], // (name, addr, size)
    ) -> Result<WasmModule, TranspileError>;

    /// Whether this transpiler is functional (vs. a stub).
    fn is_available(&self) -> bool;

    /// Human-readable name for logging.
    fn name(&self) -> &str;
}

/// Stub transpiler that returns errors so callbacks execute server-side (POST -> native -> HTML).
pub struct StubTranspiler;

impl Transpiler for StubTranspiler {
    fn lift_function(
        &self,
        fn_name: &str,
        _fn_addr: usize,
        _fn_size: usize,
        _kind: &str,
    ) -> Result<WasmModule, TranspileError> {
        Err(TranspileError {
            fn_name: fn_name.to_string(),
            reason: "transpiler not yet implemented (Phase 0 stub — callbacks run server-side)"
                .into(),
        })
    }

    fn lift_and_link_framework(
        &self,
        _functions: &[(String, usize, usize)],
    ) -> Result<WasmModule, TranspileError> {
        Err(TranspileError {
            fn_name: "azul-mini".into(),
            reason: "transpiler not yet implemented (Phase 0 stub)".into(),
        })
    }

    fn lift_and_link_eventloop(
        &self,
        _symbols: &[(String, usize, usize)],
    ) -> Result<WasmModule, TranspileError> {
        Err(TranspileError {
            fn_name: "azul-mini".into(),
            reason: "transpiler not yet implemented (Phase 0 stub)".into(),
        })
    }

    fn is_available(&self) -> bool {
        false
    }

    fn name(&self) -> &str {
        "StubTranspiler (Phase 0)"
    }
}

/// Returns the default transpiler: `RemillTranspiler` when `web-transpiler` is enabled, or [`StubTranspiler`].
pub fn default_transpiler(settings: &WebLiftSettings) -> Box<dyn Transpiler> {
    #[cfg(feature = "web-transpiler")]
    {
        Box::new(crate::web::transpiler_remill::RemillTranspiler::new(
            settings.clone(),
        ))
    }
    #[cfg(not(feature = "web-transpiler"))]
    {
        let _ = settings;
        Box::new(StubTranspiler)
    }
}
