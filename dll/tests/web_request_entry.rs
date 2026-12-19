//! Runs the unit tests from `src/web/request_entry_test.rs` (the request entries the web build
//! lifts: answer, pump, resume) via
//! `cargo test -p azul-dll --features web --test web_request_entry`, because the crate's library
//! test target does not compile with `--features web` yet (see `web_lift_settings` in Cargo.toml).
#![cfg(all(feature = "web", az_desktop))]

/// `crate::web` as the test file names it inside the library.
mod web {
    pub use azul::web::*;
}

#[path = "../src/web/request_entry_test.rs"]
mod cases;
