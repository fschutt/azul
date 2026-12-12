//! The most of everything. A limit caps and says so with a sentence. It never crashes.
//!
//! lane L1: owns this file. It adds the diagnostics (what is said when a cap is hit) and the
//! setting that raises the row cap. The numbers below are the ones the design names (sections 6.5
//! and 14.2).

/// The most rows one list query returns.
pub const MAX_ROWS: usize = 100_000;
/// The longest text of one field, in bytes (64 KiB).
pub const MAX_TEXT_BYTES: usize = 65_536;
/// The most parameters one statement takes.
pub const MAX_PARAMS: usize = 64;
/// The longest text of one scene, in bytes (16 MiB, the cap of the e2e runner and of `azul-appkit`).
pub const MAX_SCENE_BYTES: usize = azul_appkit::app_state::MAX_STATE_BYTES;
/// The largest CSV file the import reads, in bytes (64 MiB).
pub const MAX_CSV_BYTES: usize = 64 << 20;
/// The longest email address, in characters.
pub const MAX_EMAIL_CHARS: usize = 254;
/// The longest name of a person or a company, in characters.
pub const MAX_NAME_CHARS: usize = 200;
/// The shortest password, in characters.
pub const MIN_PASSWORD_CHARS: usize = 12;
/// The longest password, in characters.
pub const MAX_PASSWORD_CHARS: usize = 1_024;

#[cfg(test)]
#[path = "limits_test.rs"]
mod limits_test;
