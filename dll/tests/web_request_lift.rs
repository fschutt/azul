//! Runs the unit tests from `src/web/transpiler_remill_test.rs` (the wrapper shapes of the request
//! entries and of a resume, the mini forwarders) via
//! `cargo test -p azul-dll --features web-transpiler --test web_request_lift`, because the crate's
//! library test target does not compile with `--features web` yet (see `web_lift_settings` in
//! Cargo.toml).
#![cfg(all(feature = "web-transpiler", az_desktop))]

/// `crate::web` as the test file names it inside the library.
mod web {
    pub use azul::web::*;
}

#[path = "../src/web/transpiler_remill_test.rs"]
mod cases;
