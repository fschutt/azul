//! GUI-free demonstration of the `Transpiler` trait, decoupled from window and event-loop types.
//!
//! Run with the stub web backend (no remill toolchain):
//!     cargo run --release -p azul-dll --no-default-features \
//!         --features "web link-static" --example transpile_fn
//!
//! Run with the remill-backed transpiler (requires `third_party/remill-rs` and LLVM):
//!     cargo run --release -p azul-dll --no-default-features \
//!         --features "web-transpiler link-static" --example transpile_fn

use azul::web::{
    lift_settings::WebLiftSettings,
    transpiler::{default_transpiler, Transpiler},
};

/// Trivial leaf function used as a minimal lift target.
///
/// Marked `#[inline(never)]` so the symbol stays in the binary for `dladdr` resolution.
#[inline(never)]
#[no_mangle]
pub extern "C" fn azul_demo_add(a: i32, b: i32) -> i32 {
    a + b
}

fn main() {
    // Lift environment (tool paths, caches, tracers), read once here and handed down.
    let settings = WebLiftSettings::from_process();
    let t = default_transpiler(&settings);
    println!("Using transpiler: {}", t.name());
    println!("Available:        {}", t.is_available());

    let fn_addr = azul_demo_add as usize;
    let fn_size: usize = 64;

    // `Callback` is the canonical callback shape: `fn(AzRefAny, AzCallbackInfo) -> AzUpdate`.
    match t.lift_function("azul_demo_add", fn_addr, fn_size, "Callback") {
        Ok(module) => {
            println!(
                "Lifted azul_demo_add → {} WASM bytes (content hash {})",
                module.bytes.len(),
                module.content_hash
            );
            println!("Exports: {:?}", module.exports);
            println!("Imports from azul-mini: {:?}", module.imports_from_mini);
        }
        Err(e) => {
            println!("Lift failed (expected with stub transpiler): {}", e);
            println!(
                "Native call still works: azul_demo_add(2, 3) = {}",
                azul_demo_add(2, 3)
            );
        }
    }
}
