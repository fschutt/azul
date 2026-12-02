//! PHP Zend-engine extension entry point (feature `php-extension`, built via `ext-php-rs`).
//!
//! Zend supports invoking PHP closures from pinned C function pointers, enabling the standard
//! host-invoker callback pattern. Generated PHP glue lives in `target/codegen/php_api.rs`
//! (from `doc/src/codegen/v2/lang_php_ext.rs`; regenerate with `cd doc && cargo run --release -- codegen all`).
//!
//! Build on macOS arm64:
//! `LIBCLANG_PATH=/Library/Developer/CommandLineTools/usr/lib DYLD_FALLBACK_LIBRARY_PATH=$LIBCLANG_PATH RUSTFLAGS="-C link-arg=-undefined -C link-arg=dynamic_lookup" cargo build --release -p azul-dll --features php-extension`
//! (On Linux, use `RUSTFLAGS="-C link-arg=-Wl,--unresolved-symbols=ignore-in-object-files"`.)

// C-ABI host-invoker symbols live in this same cdylib (`target/codegen/dll_api_internal.rs`),
// so declare them as `extern "C"` without `#[link]`.
extern "C" {
    fn AzApp_setHostHandleReleaser(releaser: Option<unsafe extern "C" fn(id: u64)>);
    /// Registers the generic fallback invoker called for callback kinds without a per-kind setter (`kind` is the C wrapper name).
    fn AzApp_setGenericInvoker(
        invoker: Option<
            unsafe extern "C" fn(
                handle: u64,
                kind: *const core::ffi::c_char,
                args: *const *const core::ffi::c_void,
                n_args: usize,
                ret: *mut core::ffi::c_void,
            ),
        >,
    );
}

// Pull in the generated bindings. The generator emits ext-php-rs
// macro calls qualified through `::ext_php_rs::...` paths, so no
// `use ext_php_rs::prelude::*` is required at the include site.
include!(concat!(
    env!("AZ_CODEGEN_DIR_RESOLVED"),
    "/php_api.rs"
));
