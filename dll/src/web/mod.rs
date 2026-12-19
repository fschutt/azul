//! Web backend for Azul (`AZ_BACKEND=web://ip:port`).
//!
//! Runs Azul as an HTTP server instead of opening a native window, executing layout callbacks
//! natively, rendering routes to HTML + `#az_N` CSS rules, and lifting callbacks/eventloop
//! code into WASM modules (`azul-mini.wasm`, `/az/cb/`, `/az/layout/`, `/az/fn/`).

pub mod classify;
pub mod config;
pub mod eventloop;
pub mod headless;
pub mod html_render;
pub mod hydration;
#[cfg(feature = "web-transpiler")]
pub mod lift_audit;
pub mod lift_settings;
pub mod loader_js;
#[cfg(feature = "web-transpiler-static")]
pub mod native_remill;
pub mod request_entry;
pub mod server;
#[cfg(feature = "web-transpiler")]
pub mod symbol_table;
pub mod transpiler;
#[cfg(feature = "web-transpiler")]
pub mod transpiler_remill;

/// Returns `true` when per-function WASM sharding is active (requires `web-transpiler` feature).
#[inline]
fn shards_enabled(settings: &lift_settings::WebLiftSettings) -> bool {
    cfg!(feature = "web-transpiler") && settings.shards
}

/// Internal eventloop symbols lifted into `azul-mini.wasm` (synced with `eventloop` exports).
///
/// Generates both `EVENTLOOP_SYMBOLS` and [`eventloop_symbol_addr`], using direct `fn as usize`
/// resolution so statically linked binaries without export tables still resolve symbols.
macro_rules! eventloop_symbols {
    ($($name:ident),* $(,)?) => {
        pub const EVENTLOOP_SYMBOLS: &[&str] = &[$(stringify!($name)),*];

        /// Resolve an eventloop symbol to its in-process address the
        /// direct way (same-crate `fn as usize`). Superset-safe: names
        /// outside the generated list return `None`.
        fn eventloop_symbol_addr(name: &str) -> Option<usize> {
            match name {
                $(stringify!($name) => Some(eventloop::$name as usize),)*
                _ => None,
            }
        }
    };
}

eventloop_symbols![
    AzStartup_alloc,
    AzStartup_free,
    // WEB-FONT-VIA-JS: JS registers a fallback-font buffer it wrote into wasm memory.
    AzStartup_setFallbackFont,
    AzStartup_init,
    AzStartup_hydrate,
    // Reflection-based hydration for models whose raw bytes are
    // meaningless in the guest (see doc/web-json-hydrate-plan.md).
    AzStartup_hydrateJson,
    AzStartup_dispatchEvent,
    AzStartup_registerStateDeserializer,
    // M9-2: Layout-cb wasm-side LayoutCallbackInfo builder.
    AzStartup_buildLayoutInfo,
    // M9-3: Layout-cb dispatch infrastructure.
    AzStartup_setLayoutCbTableIdx,
    AzStartup_setRefAny,
    AzStartup_initLayoutCache,
    AzStartup_getCurrentDomPtr,
    AzStartup_getLastLayoutStatus,
    AzStartup_getCascadeProbe,
    AzStartup_pokeLastLayout,
    // M9-4: WASM-side hit-test (stub, returns last registered cb node).
    AzStartup_registerCbNode,
    // per-EventFilter dispatch — registerCbNode + the event kind.
    AzStartup_registerCbNodeKind,
    AzStartup_hitTest,
    // M9-5: TLV patch emission.
    AzStartup_buildCounterPatch,
    // M9-6: wasm-resident dispatch state setters.
    AzStartup_setModelPtr,
    AzStartup_setDisplayNode,
    // StyledDom hydration and cascade walk helpers.
    AzStartup_hydrateStyledDom,
    AzStartup_isStyledDomHydrated,
    AzStartup_getDomNodeCount,
    AzStartup_getStyledDomNodeCount,
    AzStartup_getStyledDomPtr,
    // M11 Sprint 1.C / Sprint 2: layout solver + positioned-rect
    // cache. AzStartup_hitTest now consumes the cache for real
    // bbox-walk dispatch.
    AzStartup_solveLayout,
    // M12.7: real layout solver (LayoutWindow::layout_and_generate_display_list
    // → taffy block/flex/grid). Same signature as solveLayout.
    AzStartup_solveLayoutReal,
    AzStartup_isLayoutSolved,
    AzStartup_getPositionedRectsLen,
    AzStartup_getPositionedRectsPtr,
    // M11 Sprint 3: relayout + generalized patch builder for
    // SetText / SetAttr / SetInlineStyle / RemoveNode / InsertNode.
    // The JS decoder switches on kind.
    AzStartup_relayout,
    AzStartup_buildPatch,
    // M11 Sprint 5: VirtualView infrastructure (threshold + provider
    // table-idx). Full auto-virtualization pending Box::new init gap.
    AzStartup_setAutoVirtualizeThreshold,
    AzStartup_getAutoVirtualizeThreshold,
    AzStartup_setVirtualViewProvider,
    // B3 R4: requests the host answers. Mini forwards to the lifted request entries
    // (`request_entry`) through the table and patches like a dispatch.
    AzStartup_setRequestEntries,
    AzStartup_answer,
    AzStartup_pump,
    AzStartup_getRequestStatus,
];

/// The request entries (`request_entry`) every web build lifts with the app, each as a module of
/// its own under `/az/cb/<name>.<hash>.wasm`: `(name, callback kind of its wrapper)`. The loader
/// finds them by name in the manifest's `callbacks`.
pub const REQUEST_ENTRIES: [(&str, &str); 2] = [
    ("AzRequest_hostAnswer", "RequestHostAnswer"),
    ("AzRequest_pump", "RequestPump"),
];

/// The in-process address of a [`REQUEST_ENTRIES`] function (`fn as usize`, which also keeps the
/// export in a statically linked binary).
fn request_entry_addr(name: &str) -> Option<usize> {
    match name {
        "AzRequest_hostAnswer" => Some(request_entry::AzRequest_hostAnswer as usize),
        "AzRequest_pump" => Some(request_entry::AzRequest_pump as usize),
        _ => None,
    }
}

use std::{
    collections::{BTreeMap, HashMap},
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use azul_core::{
    callbacks::{CoreCallback, LayoutCallback},
    refany::RefAny,
    resources::{AppConfig, RouteMatch},
};
use lift_settings::WebLiftSettings;
use azul_layout::window_state::WindowCreateOptions;
use rust_fontconfig::{registry::FcFontRegistry, FcFontCache};

use crate::desktop::shell2::common::WindowError;

/// FNV-1a 64-bit offset basis. Shared with `html_render::content_hash`
/// so that all cache-busting URLs in the web backend use the same hash
/// family.
pub(crate) const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
pub(crate) const FNV_PRIME: u64 = 0x100000001b3;

/// FNV-1a 64-bit hash, formatted as a 16-char hex string.
pub(crate) fn fnv1a64_hex(data: &[u8]) -> String {
    let mut hash: u64 = FNV_OFFSET_BASIS;
    for byte in data {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    format!("{:016x}", hash)
}

/// Lifted layout-callback WASM module (one per unique `LayoutCallback` pointer across routes).
///
/// Note: currently wrapped with the standard callback PCS without seeding the AArch64 `X8`
/// aggregate return pointer for `AzStyledDom`, so `loader.js` preloads but does not invoke it yet.
#[derive(Debug, Clone)]
pub struct LayoutWasm {
    /// Resolved symbol name (or `cb_{addr:x}` fallback).
    pub name: String,
    /// FNV-1a 64-bit hash of `name`, used as `{hash}` in the served URL.
    pub content_hash: String,
    /// dladdr-resolved symbol address.
    pub fn_addr: usize,
    /// The lifted WASM bytes. Empty if the lift errored (transpiler
    /// unavailable, dlsym miss, etc.); the route handler then 404s.
    pub wasm_bytes: Vec<u8>,
    /// `true` when the bytes came from the real lift; `false` when the
    /// lift errored. Surfaces in `eprintln!` logging for debugging.
    pub is_client_side: bool,
    /// M10-D: canonical addresses of every BoundaryImport surfaced
    /// during this layout cb's transitive lift. See [`BoundaryWasm`].
    pub used_boundaries: Vec<usize>,
}

/// Per-function WASM shard for a factored-out `api.json::Framework` symbol.
/// Dependent modules import `env.sub_<canonical_synth_hex>`, wired at instantiate time via manifest.
#[derive(Debug, Clone)]
pub struct BoundaryWasm {
    /// Canonical (PLT-chased) address used to deduplicate `used_boundaries` across lifts.
    pub canonical_addr: usize,
    /// Canonical C-API name (`AzRefAny_clone`, `AzDom_addChild`, etc.) shown in `/az/fn/<name>.<hash>.wasm`.
    pub canonical_name: String,
    /// The wasm-export name JS resolves: always
    /// `sub_<canonical_synth_hex>`. Matches the env-import wasm-ld
    /// emits in dependent shards.
    pub body_export: String,
    /// FNV-1a 64-bit hash of the wasm bytes. Used in the served URL.
    pub content_hash: String,
    /// The shard's wasm bytes.
    pub wasm_bytes: Vec<u8>,
    /// Canonical addresses of other boundary functions transitively referenced by this shard.
    pub transitive_boundaries: Vec<usize>,
}

/// A discovered callback and its WASM module (if transpiled).
#[derive(Debug, Clone)]
pub struct CallbackWasm {
    /// Callback name (derived from symbol name via dladdr / SymFromAddr).
    pub name: String,
    /// Content hash for cache-busting (FNV-1a 64-bit of `name`).
    pub content_hash: String,
    /// Symbol start address (`dli_saddr` if resolved, otherwise raw fn pointer) read by the lifter.
    pub fn_addr: usize,
    /// Byte window read starting at `fn_addr` (currently fixed to [`LIFT_READ_WINDOW`]).
    pub fn_size: usize,
    /// WASM bytes. Empty until the remill-based transpiler is wired up.
    pub wasm_bytes: Vec<u8>,
    /// Whether this callback can run client-side (transpiled to WASM)
    /// or must fall back to server-side execution.
    pub is_client_side: bool,
    /// Canonical addresses of boundary imports surfaced during this callback's lift (empty when bundled).
    pub used_boundaries: Vec<usize>,
}

/// One callback found while walking a route's `StyledDom`, bound to a
/// concrete synthetic `az_N` node ID.
#[derive(Debug, Clone)]
pub struct DiscoveredCallback {
    /// `az_N` synthetic node ID within the host route's render.
    pub node_idx: u32,
    /// Resolved symbol name (or `cb_{addr:x}` fallback).
    pub name: String,
    /// FNV-1a 64-bit hash of `name`, used in `/az/cb/{name}.{hash}.wasm`.
    pub content_hash: String,
    /// The underlying callback (carries the fn-pointer usize plus the
    /// optional ctx for managed-FFI hosts).
    pub callback: CoreCallback,
    /// Symbol start address (`dli_saddr` when aligned down from an authenticated/offset pointer).
    pub fn_addr: usize,
    /// Conservative byte window the lift pipeline reads from `fn_addr`.
    /// Fixed-size today (see [`LIFT_READ_WINDOW`]).
    pub fn_size: usize,
}

/// Symbol metadata returned by [`resolve_fn_ptr`] (`name`, canonical start `addr`, and read window `size`).
#[derive(Debug, Clone)]
pub struct FnPtrSymbol {
    pub name: String,
    pub addr: usize,
    pub size: usize,
}

/// Fallback byte window (4 KiB = 1024 AArch64 instructions) when `SymbolTable` lacks an exact size;
/// remill stops at the first `ret`.
const LIFT_READ_WINDOW: usize = 4096;

// PLT stub chains are precomputed in `SymbolTable::chain` at startup and resolved via `SymbolTable::resolve`.

/// Resolves a function pointer to `(name, addr, size)` using `SymbolTable` (with exact sizes and
/// precomputed PLT-stub chasing), falling back to `dladdr` if unavailable or missing.
pub(crate) fn resolve_fn_ptr(fn_ptr: usize) -> FnPtrSymbol {
    #[cfg(feature = "web-transpiler")]
    if let Some(table) = symbol_table::get() {
        if let Some(entry) = table.resolve(fn_ptr) {
            return FnPtrSymbol {
                name: entry.canonical_name.clone(),
                addr: entry.canonical_addr,
                size: if entry.size > 0 {
                    entry.size
                } else {
                    LIFT_READ_WINDOW
                },
            };
        }
        // Chase MSVC `/INCREMENTAL` 5-byte `E9 rel32` ILT jump islands to their real PDB symbol target
        // so remill lifts the function body rather than an out-of-window stub jump.
        if let Some(target) = chase_ilt_thunk(fn_ptr) {
            if let Some(entry) = table.resolve(target) {
                return FnPtrSymbol {
                    name: entry.canonical_name.clone(),
                    addr: entry.canonical_addr,
                    size: if entry.size > 0 {
                        entry.size
                    } else {
                        LIFT_READ_WINDOW
                    },
                };
            }
        }
    }
    // Pre-M8.8 fallback path.
    resolve_fn_ptr_dladdr(fn_ptr)
}

/// Follows a single MSVC incremental-link jump island (`E9 rel32` or `FF 25 disp32` IAT jump)
/// to its target address on Windows, returning `None` otherwise.
#[cfg(all(feature = "web-transpiler", target_os = "windows"))]
fn chase_ilt_thunk(addr: usize) -> Option<usize> {
    if addr == 0 {
        return None;
    }
    // SAFETY: addr came from a live function pointer captured during
    // the route walk, so the 6 bytes at the island are mapped, readable
    // .text. We only read.
    let b = unsafe { core::slice::from_raw_parts(addr as *const u8, 6) };
    if b[0] == 0xE9 {
        let rel = i32::from_le_bytes([b[1], b[2], b[3], b[4]]);
        return Some((addr as isize).wrapping_add(5).wrapping_add(rel as isize) as usize);
    }
    if b[0] == 0xFF && b[1] == 0x25 {
        let disp = i32::from_le_bytes([b[2], b[3], b[4], b[5]]);
        let slot = (addr as isize).wrapping_add(6).wrapping_add(disp as isize) as usize;
        let target = unsafe { core::ptr::read_unaligned(slot as *const u64) } as usize;
        if target >= 0x1_0000 {
            return Some(target);
        }
    }
    None
}

#[cfg(all(feature = "web-transpiler", not(target_os = "windows")))]
fn chase_ilt_thunk(_addr: usize) -> Option<usize> {
    None
}

/// Fallback `dladdr` resolver returning `cb_<hex>` when a symbol cannot be resolved.
fn resolve_fn_ptr_dladdr(fn_ptr: usize) -> FnPtrSymbol {
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "android"
    ))]
    unsafe {
        #[repr(C)]
        struct DlInfo {
            dli_fname: *const core::ffi::c_char,
            dli_fbase: *mut core::ffi::c_void,
            dli_sname: *const core::ffi::c_char,
            dli_saddr: *mut core::ffi::c_void,
        }
        extern "C" {
            fn dladdr(addr: *const core::ffi::c_void, info: *mut DlInfo) -> core::ffi::c_int;
        }
        let mut info = DlInfo {
            dli_fname: core::ptr::null(),
            dli_fbase: core::ptr::null_mut(),
            dli_sname: core::ptr::null(),
            dli_saddr: core::ptr::null_mut(),
        };
        if dladdr(fn_ptr as *const _, &mut info) != 0 && !info.dli_sname.is_null() {
            if let Ok(s) = core::ffi::CStr::from_ptr(info.dli_sname).to_str() {
                if !s.is_empty() {
                    // Strip the macOS leading `_` so the name matches
                    // what the SymbolTable would have returned.
                    let canonical = s.strip_prefix('_').unwrap_or(s).to_string();
                    return FnPtrSymbol {
                        name: canonical,
                        addr: info.dli_saddr as usize,
                        size: LIFT_READ_WINDOW,
                    };
                }
            }
        }
    }
    FnPtrSymbol {
        name: format!("cb_{:016x}", fn_ptr),
        addr: fn_ptr,
        size: LIFT_READ_WINDOW,
    }
}

/// Returns only the resolved symbol name for `fn_ptr` (prefer [`resolve_fn_ptr`] for new code).
pub(crate) fn resolve_fn_ptr_name(fn_ptr: usize) -> String {
    resolve_fn_ptr(fn_ptr).name
}

/// Resolves an exported symbol name in the current process (`dlsym(RTLD_DEFAULT, ...)` on Unix,
/// module scan on Windows), returning `None` if missing.
pub(crate) fn dlsym_self(name: &str) -> Option<usize> {
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "android"
    ))]
    unsafe {
        // Use `RTLD_DEFAULT` (-2 on macOS, null on Linux) to search the global process symbol scope.
        #[cfg(target_os = "macos")]
        const RTLD_DEFAULT: *mut core::ffi::c_void = (-2_isize) as *mut core::ffi::c_void;
        #[cfg(not(target_os = "macos"))]
        const RTLD_DEFAULT: *mut core::ffi::c_void = core::ptr::null_mut();

        extern "C" {
            fn dlsym(
                handle: *mut core::ffi::c_void,
                symbol: *const core::ffi::c_char,
            ) -> *mut core::ffi::c_void;
        }
        let c_name = std::ffi::CString::new(name).ok()?;
        let ptr = dlsym(RTLD_DEFAULT, c_name.as_ptr());
        if ptr.is_null() {
            None
        } else {
            Some(ptr as usize)
        }
    }
    #[cfg(target_os = "windows")]
    unsafe {
        // Scan non-system loaded modules via `GetProcAddress` (skipping Windows system DLLs).
        type Hmodule = *mut core::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut core::ffi::c_void;
            fn K32EnumProcessModules(
                process: *mut core::ffi::c_void,
                modules: *mut Hmodule,
                cb: u32,
                needed: *mut u32,
            ) -> i32;
            fn GetModuleFileNameW(module: Hmodule, filename: *mut u16, size: u32) -> u32;
            fn GetProcAddress(
                module: Hmodule,
                name: *const core::ffi::c_char,
            ) -> *mut core::ffi::c_void;
        }
        let c_name = std::ffi::CString::new(name).ok()?;
        let mut modules: Vec<Hmodule> = vec![core::ptr::null_mut(); 1024];
        let mut needed: u32 = 0;
        if K32EnumProcessModules(
            GetCurrentProcess(),
            modules.as_mut_ptr(),
            (modules.len() * core::mem::size_of::<Hmodule>()) as u32,
            &mut needed,
        ) == 0
        {
            return None;
        }
        let count = (needed as usize / core::mem::size_of::<Hmodule>()).min(modules.len());
        for &module in &modules[..count] {
            if module.is_null() {
                continue;
            }
            let mut buf = [0u16; 1024];
            let len = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32);
            if len > 0 {
                let path = std::path::PathBuf::from({
                    use std::os::windows::ffi::OsStringExt;
                    std::ffi::OsString::from_wide(&buf[..len as usize])
                });
                let lower = path.to_string_lossy().to_ascii_lowercase();
                if lower.contains(":\\windows\\") || lower.contains(":/windows/") {
                    continue;
                }
            }
            let ptr = GetProcAddress(module, c_name.as_ptr());
            if !ptr.is_null() {
                return Some(ptr as usize);
            }
        }
        None
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_os = "windows"
    )))]
    {
        let _ = name;
        None
    }
}

/// Deduplicates `DiscoveredCallback`s across routes by resolved function address and lifts each
/// into a [`CallbackWasm`] (falling back to a no-op stub on failure).
pub fn discover_and_transpile_callbacks(
    discovered_per_route: &BTreeMap<String, Vec<DiscoveredCallback>>,
    settings: &WebLiftSettings,
) -> Vec<CallbackWasm> {
    // Deduplicate by resolved `fn_addr` so shared callbacks produce a single WASM module.
    let mut seen: BTreeMap<usize, ()> = BTreeMap::new();
    let mut out = Vec::new();

    // Construct the active transpiler (`RemillTranspiler` when `web-transpiler` is enabled, else stub).
    let transpiler = transpiler::default_transpiler(settings);
    let transpiler_available = transpiler.is_available();
    eprintln!(
        "[azul-web] transpiler: {} (available={})",
        transpiler.name(),
        transpiler_available
    );

    for (_pattern, list) in discovered_per_route.iter() {
        for d in list {
            if seen.insert(d.fn_addr, ()).is_none() {
                let (wasm_bytes, is_client_side, used_boundaries) = lift_or_noop(
                    transpiler.as_ref(),
                    transpiler_available,
                    &d.name,
                    d.fn_addr,
                    d.fn_size,
                    // Widget callbacks use the canonical `Callback` signature: `fn(AzRefAny, AzCallbackInfo) -> AzUpdate`.
                    "Callback",
                );
                out.push(CallbackWasm {
                    name: d.name.clone(),
                    content_hash: d.content_hash.clone(),
                    fn_addr: d.fn_addr,
                    fn_size: d.fn_size,
                    wasm_bytes,
                    is_client_side,
                    used_boundaries,
                });
            }
        }
    }
    out
}

/// Attempts to lift a function to WASM, returning a no-op stub with `is_client_side = false` if
/// the transpiler is unavailable or fails.
fn lift_or_noop(
    transpiler: &dyn transpiler::Transpiler,
    transpiler_available: bool,
    name: &str,
    fn_addr: usize,
    fn_size: usize,
    kind: &str,
) -> (Vec<u8>, bool, Vec<usize>) {
    if !transpiler_available {
        return (emit_noop_callback_wasm(), false, Vec::new());
    }
    match transpiler.lift_function(name, fn_addr, fn_size, kind) {
        Ok(module) => {
            eprintln!(
                "[azul-web]   lifted: {} → {} bytes ({} exports, {} mini imports, {} boundary \
                 imports) [kind={}]",
                name,
                module.bytes.len(),
                module.exports.len(),
                module.imports_from_mini.len(),
                module.used_boundaries.len(),
                kind,
            );
            (module.bytes, true, module.used_boundaries)
        }
        Err(e) => {
            eprintln!(
                "[azul-web]   lift failed for {}: {} — falling back to no-op",
                name, e.reason
            );
            (emit_noop_callback_wasm(), false, Vec::new())
        }
    }
}

/// Canonical export name invoked by `loader.js` on every lifted per-callback WASM module.
pub const WASM_CALLBACK_EXPORT: &str = "callback";

/// Emits a minimal (~43-byte) WASM module exporting `(i32, i32) -> i32` returning `0` (`Update::DoNothing`)
/// as a fallback when a callback cannot be lifted.
fn emit_noop_callback_wasm() -> Vec<u8> {
    // Minimal WASM binary layout (single-byte LEB128 sizes, all lengths < 128):
    // magic+version, type `(i32, i32) -> i32`, func 0, export `WASM_CALLBACK_EXPORT`, body `i32.const 0`.
    const I32: u8 = 0x7F;
    let export_name = WASM_CALLBACK_EXPORT.as_bytes();

    let mut out: Vec<u8> = Vec::with_capacity(64);

    // Magic + version
    out.extend_from_slice(&[0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00]);

    // Type section: id=1, body = num_types(1) + [functype]
    //   functype = 0x60 0x02 i32 i32 0x01 i32
    let type_body: [u8; 7] = [0x01, 0x60, 0x02, I32, I32, 0x01, I32];
    out.push(0x01);
    out.push(type_body.len() as u8);
    out.extend_from_slice(&type_body);

    // Function section: id=3, body = num_funcs(1) + type_idx(0)
    out.extend_from_slice(&[0x03, 0x02, 0x01, 0x00]);

    // Export section: id=7, body = num_exports(1) + [export]
    //   export = name_len + name_bytes + kind(0=fn) + fn_idx(0)
    let mut export_body: Vec<u8> = Vec::with_capacity(4 + export_name.len());
    export_body.push(0x01); // num_exports
    export_body.push(export_name.len() as u8);
    export_body.extend_from_slice(export_name);
    export_body.push(0x00); // export kind: function
    export_body.push(0x00); // function index: 0
    out.push(0x07);
    out.push(export_body.len() as u8);
    out.extend_from_slice(&export_body);

    // Code section: id=10, body = num_funcs(1) + [code]
    //   code = body_size + locals_count(0) + i32.const 0 (0x41 0x00) + end (0x0B)
    //   body bytes after body_size = 4
    let code_body: [u8; 6] = [0x01, 0x04, 0x00, 0x41, 0x00, 0x0B];
    out.push(0x0A);
    out.push(code_body.len() as u8);
    out.extend_from_slice(&code_body);

    out
}

/// Minimal valid WASM module: `\0asm` magic + version 1.
const WASM_HEADER: [u8; 8] = [
    0x00, 0x61, 0x73, 0x6D, // \0asm magic
    0x01, 0x00, 0x00, 0x00, // version 1
];

/// Returns an 8-byte valid empty WASM stub when `azul-mini.wasm` cannot be lifted.
fn generate_mini_wasm_stub() -> Vec<u8> {
    WASM_HEADER.to_vec()
}

/// Lifts every unique boundary address (plus transitive dependencies via BFS) into sorted [`BoundaryWasm`] shards.
/// Returns an empty vector when sharding is disabled or the transpiler is unavailable.
#[cfg(feature = "web-transpiler")]
pub fn lift_boundary_shards(
    initial_boundaries: &[usize],
    settings: &WebLiftSettings,
) -> Vec<BoundaryWasm> {
    use std::collections::{HashSet, VecDeque};

    use transpiler::Transpiler;

    if !settings.shards {
        // Legacy bundled mode embeds framework symbols inline.
        return Vec::new();
    }

    let transpiler = transpiler_remill::RemillTranspiler::new(settings.clone());
    if !transpiler.is_available() {
        eprintln!("[azul-web] boundary-lift: transpiler unavailable, skipping shards");
        return Vec::new();
    }

    let mut pending: VecDeque<usize> = initial_boundaries.iter().copied().collect();
    let mut done: HashSet<usize> = HashSet::new();
    let mut shards: Vec<BoundaryWasm> = Vec::new();

    while let Some(addr) = pending.pop_front() {
        if !done.insert(addr) {
            continue;
        }
        match transpiler.lift_boundary_to_wasm(addr) {
            Ok(shard) => {
                eprintln!(
                    "[azul-web]   boundary[{}]: lifted {} addr=0x{:016x} → {} bytes ({} \
                     transitive boundaries)",
                    shards.len() + 1,
                    shard.canonical_name,
                    shard.canonical_addr,
                    shard.wasm_bytes.len(),
                    shard.transitive_boundaries.len(),
                );
                for trans in &shard.transitive_boundaries {
                    if !done.contains(trans) {
                        pending.push_back(*trans);
                    }
                }
                shards.push(BoundaryWasm {
                    canonical_addr: shard.canonical_addr,
                    canonical_name: shard.canonical_name,
                    body_export: shard.body_export,
                    content_hash: shard.content_hash,
                    wasm_bytes: shard.wasm_bytes,
                    transitive_boundaries: shard.transitive_boundaries,
                });
            }
            Err(e) => {
                eprintln!(
                    "[azul-web]   boundary: lift failed for canonical_addr=0x{:x}: {} — skipping",
                    addr, e.reason,
                );
            }
        }
    }
    shards.sort_by_key(|s| s.canonical_addr);
    eprintln!(
        "[azul-web] boundary-lift: {} shards total ({} initial seeds)",
        shards.len(),
        initial_boundaries.len(),
    );
    shards
}

/// No-op stub for builds without `web-transpiler`.
#[cfg(not(feature = "web-transpiler"))]
pub fn lift_boundary_shards(
    _initial_boundaries: &[usize],
    _settings: &WebLiftSettings,
) -> Vec<BoundaryWasm> {
    Vec::new()
}

/// Lifts each unique `LayoutCallback` pointer into a [`LayoutWasm`] module, falling back to a no-op stub on failure.
pub fn lift_layout_callbacks(
    layout_callbacks: &[LayoutCallback],
    settings: &WebLiftSettings,
) -> Vec<LayoutWasm> {
    let transpiler = transpiler::default_transpiler(settings);
    let transpiler_available = transpiler.is_available();
    let mut seen: BTreeMap<usize, ()> = BTreeMap::new();
    let mut out: Vec<LayoutWasm> = Vec::new();
    for cb in layout_callbacks {
        let cb_addr = cb.cb as usize;
        if seen.insert(cb_addr, ()).is_some() {
            continue;
        }
        let sym = resolve_fn_ptr(cb_addr);
        let (wasm_bytes, is_client_side, used_boundaries) = lift_or_noop(
            transpiler.as_ref(),
            transpiler_available,
            &sym.name,
            sym.addr,
            sym.size,
            // `LayoutCallback` returns an >16B `AzDom` aggregate, so the wrapper expects an `out_ptr` for `X8` (`Pcs::HiddenPtrReturn`).
            "LayoutCallback",
        );
        eprintln!(
            "[azul-web]   layout-cb: {:<40} addr=0x{:016x} wasm={} client_side={}",
            sym.name,
            sym.addr,
            wasm_bytes.len(),
            is_client_side,
        );
        let content_hash = fnv1a64_hex(sym.name.as_bytes());
        out.push(LayoutWasm {
            name: sym.name,
            content_hash,
            fn_addr: sym.addr,
            wasm_bytes,
            is_client_side,
            used_boundaries,
        });
    }
    out
}

/// Lifts the [`REQUEST_ENTRIES`] into one module each, served like a callback under `/az/cb/`.
/// Every web build has them, whether the app issues requests or not: the loader puts them into
/// the table and tells mini their slots (`AzStartup_setRequestEntries`). A failed lift is a no-op
/// module with `is_client_side = false`, which the loader leaves out of the table.
pub fn lift_request_entries(settings: &WebLiftSettings) -> Vec<CallbackWasm> {
    let transpiler = transpiler::default_transpiler(settings);
    let transpiler_available = transpiler.is_available();
    let mut out = Vec::with_capacity(REQUEST_ENTRIES.len());
    for (name, kind) in REQUEST_ENTRIES {
        let Some(addr) = request_entry_addr(name) else {
            continue;
        };
        let sym = resolve_fn_ptr(addr);
        let (wasm_bytes, is_client_side, used_boundaries) = lift_or_noop(
            transpiler.as_ref(),
            transpiler_available,
            name,
            sym.addr,
            sym.size,
            kind,
        );
        eprintln!(
            "[azul-web]   request entry: {:<24} addr=0x{:016x} wasm={} client_side={}",
            name,
            sym.addr,
            wasm_bytes.len(),
            is_client_side,
        );
        out.push(CallbackWasm {
            // the served name is the entry's own, whatever the symbol table calls it
            name: name.to_string(),
            content_hash: fnv1a64_hex(&wasm_bytes),
            fn_addr: sym.addr,
            fn_size: sym.size,
            wasm_bytes,
            is_client_side,
            used_boundaries,
        });
    }
    out
}

/// Lifts `EVENTLOOP_SYMBOLS` and `extra_roots` into `azul-mini.wasm`, falling back to the 8-byte stub on failure.
fn lift_eventloop_mini_wasm(
    extra_roots: &[(String, usize, usize)],
    settings: &WebLiftSettings,
) -> Vec<u8> {
    let transpiler = transpiler::default_transpiler(settings);
    if !transpiler.is_available() {
        eprintln!(
            "[azul-web] azul-mini: transpiler unavailable ({}), using 8-byte stub",
            transpiler.name(),
        );
        return generate_mini_wasm_stub();
    }
    let mut targets: Vec<(String, usize, usize)> = Vec::with_capacity(EVENTLOOP_SYMBOLS.len());
    for sym_name in EVENTLOOP_SYMBOLS {
        // Prefer direct `fn as usize` (required for static-linked executables) before falling back to `dlsym`.
        let Some(addr) = eventloop_symbol_addr(sym_name).or_else(|| dlsym_self(sym_name)) else {
            eprintln!(
                "[azul-web] azul-mini: could not resolve {} (direct + dlsym) — falling back to \
                 stub",
                sym_name,
            );
            return generate_mini_wasm_stub();
        };
        let sym = resolve_fn_ptr(addr);
        targets.push((sym_name.to_string(), sym.addr, sym.size));
    }
    // Include function-pointer roots unreachable from direct calls (such as state deserializers).
    for (name, addr, size) in extra_roots {
        if targets.iter().any(|(_, a, _)| a == addr) {
            continue;
        }
        eprintln!(
            "[azul-web] azul-mini: extra fn-pointer root {} addr=0x{:016x} size={}",
            name, addr, size,
        );
        targets.push((name.clone(), *addr, *size));
    }
    match transpiler.lift_and_link_eventloop(&targets) {
        Ok(module) => {
            eprintln!(
                "[azul-web] azul-mini: lifted + linked {} bytes ({} exports)",
                module.bytes.len(),
                module.exports.len(),
            );
            module.bytes
        }
        Err(e) => {
            eprintln!(
                "[azul-web] azul-mini: lift_and_link_eventloop failed for {}: {} — falling back \
                 to 8-byte stub",
                e.fn_name, e.reason,
            );
            generate_mini_wasm_stub()
        }
    }
}

/// Starts the blocking HTTP web backend (`AzBackend::Web`), lifting modules and serving routes.
pub fn run_web(
    app_data: RefAny,
    config: AppConfig,
    fc_cache: Arc<FcFontCache>,
    font_registry: Option<Arc<FcFontRegistry>>,
    root_window: WindowCreateOptions,
    web_config: config::WebConfig,
) -> Result<(), WindowError> {
    eprintln!("[azul-web] Starting web backend...");

    // Read web-lift toolchain, cache, and audit environment settings once.
    let lift_settings = WebLiftSettings::from_process();

    // Pre-validate that the root `RefAny` has a JSON serializer registered via `AZ_REFLECT_JSON`.
    {
        let pre_check = azul_layout::json::refany_serialize_to_json(&app_data);
        match pre_check {
            azul_core::json::OptionJson::None => {
                let msg = "[azul-web] FATAL: web backend requires the root RefAny to have a JSON \
                           serializer registered via AZ_REFLECT_JSON. Got AzRefAny with no toJson \
                           fn-ptr — cannot hydrate state on the wasm client. See dll/azul.h's \
                           AZ_REFLECT_JSON macro for how to register.";
                eprintln!("{}", msg);
                return Err(WindowError::PlatformError(msg.to_string()));
            }
            azul_core::json::OptionJson::Some(ref json) => {
                eprintln!(
                    "[azul-web] RefAny JSON-roundtrip check (serialized): {}",
                    json,
                );
            }
        }
    }

    // Phase A: Classify API functions (stubbed for now)
    let classification = classify::classify_api_functions();
    eprintln!(
        "[azul-web] Classified {} API functions ({} framework, {} excluded)",
        classification.total(),
        classification.framework_count(),
        classification.excluded_count(),
    );

    // Build and install the process `SymbolTable` for exact symbol sizes and PLT chains (falls back to `dladdr` on failure).
    #[cfg(feature = "web-transpiler")]
    {
        match symbol_table::SymbolTable::build_from_loaded_image(
            &classification,
            lift_settings.shards,
        ) {
            Ok(table) => {
                eprintln!(
                    "[azul-web] SymbolTable: {} entries across loaded images",
                    table.len()
                );
                let _ = symbol_table::install(table);
            }
            Err(e) => {
                eprintln!(
                    "[azul-web] SymbolTable build failed: {} — falling back to dladdr",
                    e
                );
            }
        }
    }

    // Phase B: lift `EVENTLOOP_SYMBOLS` into `azul-mini.wasm` (falls back to an 8-byte stub).
    let _ = &classification; // M8.9 will use this to wire framework-call routing.
                             // Explicitly seed the state deserializer fn pointer, which is invoked indirectly.
    let mut mini_extra_roots: Vec<(String, usize, usize)> = Vec::new();
    {
        let deser = app_data.get_deserialize_fn();
        if deser != 0 {
            let sym = resolve_fn_ptr(deser);
            mini_extra_roots.push((sym.name.clone(), sym.addr, sym.size));
        }
    }
    let mini_wasm = lift_eventloop_mini_wasm(&mini_extra_roots, &lift_settings);
    eprintln!("[azul-web] azul-mini.wasm: {} bytes", mini_wasm.len());

    // Phase D: Pre-render all routes. The walk also collects every
    // callback fn-pointer it sees, which feeds Phase C below.
    let window_state = root_window.window_state.clone();
    // LayoutCallback is not Copy (holds a host-invoker handle). Clone
    // up front so the inline-route arm (line 232) and the
    // WebServerState builder (line 325) both have an owned value.
    let default_layout_callback = root_window.window_state.layout_callback.clone();

    let mut rendered_routes: HashMap<String, server::RenderedRoute> = HashMap::new();
    let mut all_images = Vec::new();
    let mut all_fonts = Vec::new();
    let mut discovered_per_route: BTreeMap<String, Vec<DiscoveredCallback>> = BTreeMap::new();

    let routes = config.routes.as_ref();

    if routes.is_empty() {
        // No routes configured → use the root window's layout callback as "/"
        eprintln!("[azul-web] No routes configured, using root layout as /");
        let output = html_render::render_initial_page(
            &app_data,
            &default_layout_callback,
            &window_state,
            &fc_cache,
            font_registry.as_deref(),
            &mini_wasm,
            None,
            config.bundled_fonts.as_ref(),
        );
        eprintln!(
            "[azul-web] Route / : {} bytes HTML, {} images, {} fonts, {} callbacks",
            output.html.len(),
            output.images.len(),
            output.fonts.len(),
            output.callbacks.len()
        );

        let callback_index = build_callback_index(&output.callbacks);
        all_images.extend(output.images);
        all_fonts.extend(output.fonts);
        discovered_per_route.insert("/".to_string(), output.callbacks);
        rendered_routes.insert(
            "/".to_string(),
            server::RenderedRoute {
                pattern: "/".to_string(),
                html: output.html,
                layout_callback: default_layout_callback.clone(),
                callback_index,
            },
        );
    } else {
        // Pre-render each registered route
        for route in routes.iter() {
            let pattern = route.pattern.as_str();
            eprintln!("[azul-web] Pre-rendering route: {}", pattern);

            let route_match = RouteMatch {
                pattern: route.pattern.clone(),
                params: azul_core::window::StringPairVec::from_const_slice(&[]),
            };

            let output = html_render::render_initial_page(
                &app_data,
                &route.layout_callback,
                &window_state,
                &fc_cache,
                font_registry.as_deref(),
                &mini_wasm,
                Some(&route_match),
                config.bundled_fonts.as_ref(),
            );

            eprintln!(
                "[azul-web] Route {} : {} bytes HTML, {} images, {} fonts, {} callbacks",
                pattern,
                output.html.len(),
                output.images.len(),
                output.fonts.len(),
                output.callbacks.len()
            );

            // Rebase image/font IDs to avoid collisions across routes
            let img_offset = all_images.len();
            let font_offset = all_fonts.len();
            let mut html = output.html;

            // Rewrite image IDs in HTML (simple string replace)
            for img in &output.images {
                let old = format!("/az/img/{}", img.id);
                let new = format!("/az/img/{}", img.id + img_offset);
                html = html.replace(&old, &new);
            }
            for font in &output.fonts {
                let old = format!("/az/font/{}", font.id);
                let new = format!("/az/font/{}", font.id + font_offset);
                html = html.replace(&old, &new);
            }

            for mut img in output.images {
                img.id += img_offset;
                all_images.push(img);
            }
            for mut font in output.fonts {
                font.id += font_offset;
                all_fonts.push(font);
            }

            let callback_index = build_callback_index(&output.callbacks);
            discovered_per_route.insert(pattern.to_string(), output.callbacks);
            rendered_routes.insert(
                pattern.to_string(),
                server::RenderedRoute {
                    pattern: pattern.to_string(),
                    html,
                    layout_callback: route.layout_callback.clone(),
                    callback_index,
                },
            );
        }
    }

    // Phase C: lift discovered widget callbacks.
    let mut cb_wasms = discover_and_transpile_callbacks(&discovered_per_route, &lift_settings);
    eprintln!(
        "[azul-web] Discovered {} unique callbacks across {} route(s); transpile lift is stubbed",
        cb_wasms.len(),
        discovered_per_route.len(),
    );
    for cb in &cb_wasms {
        eprintln!(
            "[azul-web]   cb: {:<40} addr=0x{:016x} size={} hash={}",
            cb.name, cb.fn_addr, cb.fn_size, cb.content_hash
        );
    }

    // Phase C-request: the request entries (B3 R4), served next to the widget callbacks.
    cb_wasms.extend(lift_request_entries(&lift_settings));

    // Phase C-layout: lift unique layout callbacks served at `/az/layout/<name>.<hash>.wasm`.
    let unique_layout_callbacks: Vec<LayoutCallback> = {
        let mut seen: BTreeMap<usize, ()> = BTreeMap::new();
        let mut v: Vec<LayoutCallback> = Vec::new();
        for r in rendered_routes.values() {
            let addr = r.layout_callback.cb as usize;
            if seen.insert(addr, ()).is_none() {
                v.push(r.layout_callback.clone());
            }
        }
        v
    };
    // Dev knob: skip layout-cb lift for fast iteration while debugging
    // cb-side regressions. Set AZ_SKIP_LAYOUT_LIFT=1 to bypass.
    let mut layout_wasms = if lift_settings.skip_layout_lift {
        eprintln!("[azul-web] AZ_SKIP_LAYOUT_LIFT=1 — skipping layout-cb lift");
        Vec::new()
    } else {
        lift_layout_callbacks(&unique_layout_callbacks, &lift_settings)
    };

    eprintln!(
        "[azul-web] Pre-rendered {} routes, {} total images, {} total fonts, {} layout WASMs",
        rendered_routes.len(),
        all_images.len(),
        all_fonts.len(),
        layout_wasms.len(),
    );

    // Phase F: lift deduplicated boundary shards served at `/az/fn/<name>.<hash>.wasm` when sharding is enabled.
    let mut initial_boundaries: std::collections::HashSet<usize> = std::collections::HashSet::new();
    for cb in &cb_wasms {
        for &addr in &cb.used_boundaries {
            initial_boundaries.insert(addr);
        }
    }
    for lw in &layout_wasms {
        for &addr in &lw.used_boundaries {
            initial_boundaries.insert(addr);
        }
    }
    let initial_seeds: Vec<usize> = {
        let mut v: Vec<usize> = initial_boundaries.into_iter().collect();
        v.sort_unstable();
        v
    };
    let boundary_wasms = if shards_enabled(&lift_settings) {
        eprintln!(
            "[azul-web] M10-D: lifting boundary shards (seed_count={})",
            initial_seeds.len(),
        );
        lift_boundary_shards(&initial_seeds, &lift_settings)
    } else {
        Vec::new()
    };
    eprintln!(
        "[azul-web] Boundary shards: {} (sharded mode={})",
        boundary_wasms.len(),
        shards_enabled(&lift_settings),
    );

    // Phase D-cache: rewrite pre-rendered HTML wasm URLs from name-hash placeholders to content hashes
    // so immutable browser caching matches the current `azul-mini.wasm` build.
    {
        let mut url_rewrites: Vec<(String, String)> = Vec::new();
        for cb in &mut cb_wasms {
            if cb.wasm_bytes.is_empty() {
                continue;
            }
            let real = fnv1a64_hex(&cb.wasm_bytes);
            if real != cb.content_hash {
                url_rewrites.push((
                    format!("/az/cb/{}.{}.wasm", cb.name, cb.content_hash),
                    format!("/az/cb/{}.{}.wasm", cb.name, real),
                ));
                cb.content_hash = real;
            }
        }
        for lw in &mut layout_wasms {
            if lw.wasm_bytes.is_empty() {
                continue;
            }
            let real = fnv1a64_hex(&lw.wasm_bytes);
            if real != lw.content_hash {
                url_rewrites.push((
                    format!("/az/layout/{}.{}.wasm", lw.name, lw.content_hash),
                    format!("/az/layout/{}.{}.wasm", lw.name, real),
                ));
                lw.content_hash = real;
            }
        }
        if !url_rewrites.is_empty() {
            for route in rendered_routes.values_mut() {
                for (old, new) in &url_rewrites {
                    if route.html.contains(old.as_str()) {
                        route.html = route.html.replace(old.as_str(), new.as_str());
                    }
                }
            }
            eprintln!(
                "[azul-web] content-hashed {} wasm URL(s) in the pre-rendered HTML",
                url_rewrites.len(),
            );
        }
    }

    // Phase 0.2 preflight: report any function that lifted with __remill_error
    // (undecoded instruction) / __remill_missing_block. No-op unless AZ_PREFLIGHT=1.
    #[cfg(feature = "web-transpiler")]
    transpiler_remill::preflight_report(&lift_settings);

    // Run startup lift audit; aborts on fatal findings unless `AZ_LIFT_STRICT=0`.
    #[cfg(feature = "web-transpiler")]
    {
        let mut artifacts: Vec<(&str, &[u8])> = vec![("mini", mini_wasm.as_slice())];
        for lw in &layout_wasms {
            artifacts.push(("layout", lw.wasm_bytes.as_slice()));
        }
        for cb in &cb_wasms {
            artifacts.push(("cb", cb.wasm_bytes.as_slice()));
        }
        {
            use std::sync::atomic::Ordering;
            let hits = transpiler_remill::RELOC_CACHE_HITS.load(Ordering::Relaxed);
            let lifts = transpiler_remill::RELOC_CACHE_LIFTS.load(Ordering::Relaxed);
            eprintln!(
                "[azul-web][lift-audit] reloc-canonical cache: {hits} translated hit(s), {lifts} \
                 fresh remill lift(s)",
            );
            let snan = transpiler_remill::PREFLIGHT_SNAN_SITES.load(Ordering::Relaxed);
            let ud2 = transpiler_remill::PREFLIGHT_UD2_SITES.load(Ordering::Relaxed);
            if snan > 0 || ud2 > 0 {
                eprintln!(
                    "[azul-web][lift-audit] ✓ benign __remill_error classes: {snan} guarded \
                     fault-semantics site(s) (sNaN/div), {ud2} ud2 site(s) (faithful lifts, not \
                     counted toward F5)",
                );
            }
        }
        let preflight = transpiler_remill::preflight_entries();
        let fatal = lift_audit::run(
            &artifacts,
            transpiler::default_transpiler(&lift_settings).is_available(),
            transpiler_remill::lift_failure_count(),
            &preflight,
            lift_settings.shards,
        );
        let strict = lift_settings.lift_strict;
        if fatal {
            if strict {
                eprintln!(
                    "[azul-web][lift-audit] FATAL findings — refusing to start the server. Debug \
                     each finding (or set AZ_LIFT_STRICT=0 to serve anyway at your own risk)."
                );
                std::process::exit(1);
            } else {
                eprintln!(
                    "[azul-web][lift-audit] FATAL findings, but AZ_LIFT_STRICT=0 — serving anyway"
                );
            }
        }
    }

    // Phase E: Start HTTP server
    let bind_addr = web_config.bind;
    eprintln!("[azul-web] Listening on http://{}", bind_addr);

    // Pre-compress `mini.wasm` with brotli (quality 11 normally, or 9 if >8 MiB to keep startup fast).
    let mini_wasm_br = {
        let q = if mini_wasm.len() <= 8 * 1024 * 1024 {
            11
        } else {
            9
        };
        let br = server::brotli_compress(&mini_wasm, q);
        if let Some(ref b) = br {
            eprintln!(
                "[azul-web] mini.wasm: {} bytes raw -> {} bytes brotli (q{}, served .br to \
                 clients that accept it)",
                mini_wasm.len(),
                b.len(),
                q,
            );
        }
        br
    };

    let state = server::WebServerState {
        app_data: Arc::new(Mutex::new(app_data)),
        config,
        web_config,
        fc_cache,
        font_registry,
        window_state,
        mini_wasm,
        mini_wasm_br,
        cb_wasms,
        layout_wasms,
        boundary_wasms,
        layout_callback: default_layout_callback,
        rendered_routes,
        images: all_images,
        fonts: all_fonts,
    };

    server::run_server(bind_addr, state)
        .map_err(|e| WindowError::PlatformError(format!("Web server error: {}", e)))
}

/// Builds the `az_N` -> `CoreCallback` lookup map for `/az/exec/{node_id}` (first callback per node wins).
fn build_callback_index(discovered: &[DiscoveredCallback]) -> HashMap<u32, CoreCallback> {
    let mut idx: HashMap<u32, CoreCallback> = HashMap::new();
    for d in discovered {
        idx.entry(d.node_idx).or_insert_with(|| d.callback.clone());
    }
    idx
}
