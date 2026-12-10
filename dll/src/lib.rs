//! Azul DLL -- C-ABI bindings and public Rust API re-exports generated from `api.json` (`cd doc && cargo run --release -- codegen all`).
//!
//! Key features:
//! - Granular codegen: `cabi_internal` (transmute bodies), `cabi_export` (`#[no_mangle]`),
//!   `cabi_external` (`extern "C"` declarations), `rust_api` (`azul::*` re-exports).
//! - Build modes: `build-dll` (`cabi_export` + `rust_api` + deps), `link-static` (`cabi_internal` +
//!   `rust_api` + deps), `link-dynamic` (`cabi_external` + `rust_api`).
//! - Optional: `web` (HTML-over-HTTP backend), `python-extension` (`PyInit_azul`), `try-trait` (nightly `?` support).

#![cfg_attr(feature = "try-trait", feature(try_trait_v2))]
// Lint policy: deny correctness/safety issues, warn on style
#![deny(improper_ctypes_definitions)]
#![deny(unused_must_use)]
#![warn(clippy::all)]
// Maximal opt-in clippy/rustc lint set kept at warn level for normal builds; scripts/ci/clippy_dll.sh runs `cargo clippy -p azul-dll -- -D warnings`.
#![warn(
    clippy::pedantic,
    clippy::nursery,
    clippy::cargo,
    // missing_docs,  // TODO(docs): re-enable as a dedicated final docs pass; disabled
    //                // for now so the cleanup focuses on code-quality lints, not doc debt.
    missing_debug_implementations,
    missing_copy_implementations,
    unreachable_pub,
    unused_qualifications,
    unused_lifetimes,
    unused_import_braces,
    unused_macro_rules,
    unused_crate_dependencies,
    meta_variable_misuse,
    trivial_casts,
    trivial_numeric_casts,
    elided_lifetimes_in_paths,
    single_use_lifetimes,
    variant_size_differences,
    let_underscore_drop,
    // `unsafe_op_in_unsafe_fn` requires explicit `unsafe {}` blocks inside FFI functions;
    // `non_ascii_idents` guards against homoglyph identifiers.
    non_ascii_idents,
    unsafe_op_in_unsafe_fn,
)]
// `clippy::cargo` reads the feature names of every package of the workspace and reports them at each
// crate it checks: `test-support` is azlin-keys' (a lane's crate), not a feature of this crate.
#![allow(clippy::redundant_feature_names)]
#![allow(
    clippy::non_canonical_partial_ord_impl,
    clippy::legacy_numeric_constants,
    clippy::should_implement_trait,
    clippy::result_unit_err,
    clippy::ptr_as_ptr,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::needless_return,              // generated FFI code
    clippy::let_and_return,               // generated FFI code
    clippy::manual_map,                   // generated FFI code
    unused_imports,                        // conditional compilation
    unused_variables,                      // platform-gated code
    dead_code,                             // feature-gated code
    unused_mut,
    unused_unsafe,                         // objc2 macro expansions
    non_snake_case,                        // Win32 API naming (DwmSetWindowAttribute etc.)
    unused_doc_comments,                   // doc on macro invocations
    mismatched_lifetime_syntaxes,
    unexpected_cfgs,
    static_mut_refs,                       // TODO: migrate to OnceLock for Rust 2024
    deprecated,                            // objc2 NSOpenGL*, msg_send_id, PanicInfo
)]

// Disallow combining `web-transpiler` and `debug-server` so deployed web builds never expose the AZ_DEBUG/AZ_E2E port.
#[cfg(all(feature = "web-transpiler", feature = "debug-server"))]
compile_error!(
    "the `debug-server` feature (AZ_DEBUG port + AZ_E2E runner) must not be enabled together with \
     the web transpiler (`web-transpiler`/`web-transpiler-static`): a deployed web build must not \
     expose a debug port. Build libazulwithremill.so without `debug-server`."
);

// Global allocator selection (mutually exclusive features): affects Azul internal allocations only.
#[cfg(feature = "allocator_mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

// jemalloc lacks Windows-MSVC support, so fall back to the system allocator on Windows.
#[cfg(all(feature = "allocator_jemalloc", not(target_os = "windows")))]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[cfg(all(
    feature = "alloc-stats",
    any(feature = "allocator_mimalloc", feature = "allocator_jemalloc")
))]
compile_error!(
    "`alloc-stats` counts through the system allocator; it cannot be combined with \
     `allocator_mimalloc` or `allocator_jemalloc`."
);

/// Counting system allocator for `--features alloc-stats` builds, tracking live bytes and
/// allocations to detect leaks across repeated conformance runs.
#[cfg(feature = "alloc-stats")]
mod alloc_stats {
    use core::{
        cell::Cell,
        sync::atomic::{AtomicI64, Ordering::Relaxed},
    };
    use std::alloc::{GlobalAlloc, Layout, System};

    struct Counting;

    static LIVE_BYTES: AtomicI64 = AtomicI64::new(0);
    static LIVE_ALLOCATIONS: AtomicI64 = AtomicI64::new(0);

    std::thread_local! {
        // Const-initialized, so reading it never allocates (the allocator
        // calls this). `try_with` because a thread's TLS is gone during its
        // own teardown.
        static THREAD_LIVE_BYTES: Cell<i64> = const { Cell::new(0) };
    }

    fn count(delta: i64, allocations: i64) {
        LIVE_BYTES.fetch_add(delta, Relaxed);
        LIVE_ALLOCATIONS.fetch_add(allocations, Relaxed);
        let _ = THREAD_LIVE_BYTES.try_with(|c| c.set(c.get() + delta));
    }

    // SAFETY: every method forwards to `System` with the caller's arguments
    // unchanged; the counters are bookkeeping only.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let p = unsafe { System.alloc(layout) };
            if !p.is_null() {
                count(layout.size() as i64, 1);
            }
            p
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let p = unsafe { System.alloc_zeroed(layout) };
            if !p.is_null() {
                count(layout.size() as i64, 1);
            }
            p
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) };
            count(-(layout.size() as i64), -1);
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let p = unsafe { System.realloc(ptr, layout, new_size) };
            if !p.is_null() {
                count(new_size as i64 - layout.size() as i64, 0);
            }
            p
        }
    }

    #[global_allocator]
    static GLOBAL: Counting = Counting;

    /// Bytes libazul currently holds (`alloc-stats` builds only).
    #[no_mangle]
    pub extern "C" fn AzDebug_liveBytes() -> i64 {
        LIVE_BYTES.load(Relaxed)
    }

    /// Allocations libazul currently holds (`alloc-stats` builds only).
    #[no_mangle]
    pub extern "C" fn AzDebug_liveAllocations() -> i64 {
        LIVE_ALLOCATIONS.load(Relaxed)
    }

    /// Net bytes allocated by `libazul` on the calling thread (`alloc-stats` builds only),
    /// unaffected by background thread allocations.
    #[no_mangle]
    pub extern "C" fn AzDebug_threadLiveBytes() -> i64 {
        THREAD_LIVE_BYTES.try_with(Cell::get).unwrap_or(0)
    }
}

#[macro_use]
extern crate alloc;

/// Hint the allocator to return freed pages to the OS.
/// Call after large transient allocations are freed (e.g. after layout).
/// With `allocator_mimalloc`: calls `mi_collect(true)` for aggressive purge.
/// With `allocator_jemalloc`: calls `mallctl("arena.0.purge")`.
/// Without either: platform-specific hint (macOS `malloc_zone_pressure_relief`).
#[cfg(feature = "cabi_export")]
#[no_mangle]
pub extern "C" fn az_purge_allocator() {
    #[cfg(feature = "allocator_mimalloc")]
    {
        extern "C" {
            fn mi_collect(force: bool);
        }
        unsafe {
            mi_collect(true);
        }
    }
    #[cfg(feature = "allocator_jemalloc")]
    {
        // jemalloc: purge via the raw mallctl interface
        extern "C" {
            fn mallctl(
                name: *const u8,
                oldp: *mut core::ffi::c_void,
                oldlenp: *mut usize,
                newp: *mut core::ffi::c_void,
                newlen: usize,
            ) -> core::ffi::c_int;
        }
        unsafe {
            mallctl(
                b"arena.0.purge\0".as_ptr(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                0,
            );
        }
    }
    #[cfg(not(any(feature = "allocator_mimalloc", feature = "allocator_jemalloc")))]
    {
        #[cfg(target_os = "macos")]
        {
            extern "C" {
                fn malloc_zone_pressure_relief(zone: *mut core::ffi::c_void, goal: usize) -> usize;
            }
            unsafe {
                malloc_zone_pressure_relief(core::ptr::null_mut(), 0);
            }
        }
    }
}

// Internal crates - only needed when cabi_internal is enabled
// (pulled in by build-dll and link-static via _internal_deps)
#[cfg(feature = "cabi_internal")]
extern crate azul_core;
#[cfg(feature = "cabi_internal")]
extern crate azul_css;
#[cfg(feature = "cabi_internal")]
extern crate azul_layout;

// `getrandom` is used by desktop PKCE auth; suppress unused-crate warning when `az_desktop` is off.
#[cfg(not(az_desktop))]
use getrandom as _;

// Desktop windowing implementation, enabled when `az_desktop` is set (excluded from `link-dynamic` and `engine`).
#[cfg(az_desktop)]
pub mod desktop;
// Depends on desktop `ShellSettings`.
#[cfg(all(feature = "web-e2e-runner", az_desktop))]
pub mod e2e_web_runner;

// Single reader of process environment (`ProcessEnv`), used by `cabi_internal` and `web`.
#[cfg(any(feature = "cabi_internal", feature = "web"))]
pub mod env;

// Target-independent handles for `extra::*` features (`audio`, `video_codec`, `sqlite`, `pdf`,
// `webtransport`): re-exports `desktop::extra::*` when available, or `#[repr(C)]` stubs otherwise.
// Intentionally ungated so the module path exists on all targets.
pub mod unified;

// Web backend: serve the app as HTML over HTTP (AZ_BACKEND=web://ip:port)
#[cfg(all(feature = "web", az_desktop))]
pub mod web;

// The code that the generated `Az{Type}_toDbgString` and `Az{Type}_hash` functions share.
#[cfg(feature = "cabi_internal")]
mod ffi_glue;

// Internal FFI bindings (`cabi_internal`), generated by `cd doc && cargo run --release -- codegen all`.
//
// The bindings are generated: one shape for every type of api.json.
// The lint set above is for code that people write.
// `pedantic` and `nursery` would report about 46,000 lines of this file.
// Most of them want `Self` for the type name, `#[must_use]` on every accessor or `const fn` on every wrapper.
// A `#[must_use]` on the wrappers would also change what the callers of the Rust API are told.
// The other lints named here come from the same single shape.
// An FFI enum cannot be boxed. An `impl Default` is written out for every `Option` mirror.
// `mem::forget` ends a move out of a mirror that has no destructor.
// The same list stands on both bindings modules below.
#[cfg(feature = "cabi_internal")]
#[allow(
    clippy::pedantic,
    clippy::nursery,
    clippy::derivable_impls,
    clippy::large_enum_variant,
    clippy::forget_non_drop,
    clippy::from_over_into,
    clippy::len_without_is_empty,
    single_use_lifetimes,
    unreachable_pub
)]
mod __ffi_internal {
    include!(concat!(
        env!("AZ_CODEGEN_DIR_RESOLVED"),
        "/dll_api_internal.rs"
    ));
}

#[cfg(feature = "cabi_internal")]
pub use __ffi_internal::__dll_api_inner::dll;

#[cfg(feature = "cabi_internal")]
pub mod ffi {
    pub use crate::__ffi_internal::__dll_api_inner::*;
}

// Compile-time check that `FontRef` remains `Send + Sync` (FFI mirror impls are emitted by codegen).
#[cfg(feature = "cabi_internal")]
const _: () = {
    const fn shared_between_threads<T: Send + Sync>() {}
    shared_between_threads::<azul_css::props::basic::FontRef>();
};

// Compile-time check that generated thread-safe FFI mirrors retain `Send + Sync`.
#[cfg(any(feature = "cabi_internal", feature = "cabi_external"))]
const _: () = {
    const fn shared_between_threads<T: Send + Sync>() {}
    shared_between_threads::<dll::AzFontRef>();
    shared_between_threads::<dll::AzSpeechSession>();
    shared_between_threads::<dll::AzSpeechStream>();
};

// External FFI bindings (`cabi_external`) for `link-dynamic`, generated by `azul-doc codegen all`.

#[cfg(all(feature = "cabi_external", not(feature = "cabi_internal")))]
#[allow(
    clippy::pedantic,
    clippy::nursery,
    clippy::derivable_impls,
    clippy::large_enum_variant,
    clippy::forget_non_drop,
    clippy::from_over_into,
    clippy::len_without_is_empty,
    single_use_lifetimes,
    unreachable_pub
)]
mod __ffi_external {
    include!(concat!(
        env!("AZ_CODEGEN_DIR_RESOLVED"),
        "/dll_api_external.rs"
    ));
}

#[cfg(all(feature = "cabi_external", not(feature = "cabi_internal")))]
pub use __ffi_external::__dll_api_inner::dll;

#[cfg(all(feature = "cabi_external", not(feature = "cabi_internal")))]
pub mod ffi {
    pub use crate::__ffi_external::__dll_api_inner::*;
}

// Public Rust API re-exports (`use azul::prelude::*`, etc.), generated by `azul-doc codegen all`.

#[cfg(feature = "rust_api")]
include!(concat!(
    env!("AZ_CODEGEN_DIR_RESOLVED"),
    "/reexports.rs"
));

// Native Python values for the C-ABI collections (Option, Vec, Slice, Result). The generated
// Python module calls the macros and functions of this module.

#[cfg(feature = "python-extension")]
mod python_native;

// Python extension module (`PyInit_azul`), generated by `azul-doc codegen all`.

#[cfg(feature = "python-extension")]
mod python {
    include!(concat!(
        env!("AZ_CODEGEN_DIR_RESOLVED"),
        "/python_api.rs"
    ));
}

// Re-export the pymodule function at crate root for PyInit_azul to work
#[cfg(feature = "python-extension")]
pub use python::azul;

// CPython `Py*` symbols are intentionally left undefined in the pyo3 cdylib so the host
// interpreter resolves them at import time; C consumers link the separate python-free `libazul.so`.

// PHP extension entry point (Zend engine). Loaded via
// `php -d extension=/path/to/libazul.dylib`.
#[cfg(feature = "php-extension")]
pub mod php_extension;

// Generated FFI size and alignment tests (`cargo test`).

#[cfg(test)]
mod memtest {
    include!(concat!(
        env!("AZ_CODEGEN_DIR_RESOLVED"),
        "/memtest.rs"
    ));
}

// The ABI guard's runtime half: the generated `AzAbi_getHash` export and the
// check every binding runs before its first call (doc/src/codegen/v2/abi_guard.rs).
#[cfg(all(test, feature = "cabi_internal"))]
mod abi_guard_tests;
