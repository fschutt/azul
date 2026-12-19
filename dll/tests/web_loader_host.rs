//! Runs the unit tests from `src/web/loader_js_host_test.rs` (the loader's host registry, and its
//! host-request part under node) via
//! `cargo test -p azul-dll --features web --test web_loader_host`, because the crate's library
//! test target does not compile with `--features web` yet (see `web_lift_settings` in Cargo.toml).
//! `AZ_REQUIRE_NODE=1` fails the node test on a machine without node instead of skipping it.
#![cfg(all(feature = "web", az_desktop))]

/// `crate::web` as the test file names it inside the library.
mod web {
    pub use azul::web::*;
}

#[path = "../src/web/loader_js_host_test.rs"]
mod cases;
