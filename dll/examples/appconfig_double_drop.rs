//! Regression repro for `IconProviderHandle` double-drop inside `AzAppConfig`.
//!
//! Dropping `AzAppConfig` runs `AzAppConfig_delete` and then field drop-glue on `icon_provider`,
//! which requires `run_destructor` / `ManuallyDrop` gating on `IconProviderHandle` to avoid freeing twice.
//!
//! Run: `cargo run --release -p azul-dll --example appconfig_double_drop --features link-static`

use azul::prelude::AppConfig;

fn main() {
    let n: usize = 200_000;
    for _ in 0..n {
        let c = AppConfig::default();
        core::hint::black_box(&c);
        drop(c);
    }
    println!(
        "OK: created + dropped {} AppConfig (AzAppConfig) with no double-free",
        n
    );
}
