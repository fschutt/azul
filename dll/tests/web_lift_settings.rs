//! Runs the unit tests from `src/web/lift_settings_test.rs` via
//! `cargo test -p azul-dll --features web --test web_lift_settings` because the
//! crate's library test target does not compile with `--features web` yet.

use azul::web::lift_settings::*;

#[path = "../src/web/lift_settings_test.rs"]
mod cases;
