//! The caps of the change log (design section 7.3, rule 8). A cap is hit with a sentence, never a
//! crash.
//!
//! lane L4: owns this file.

/// The largest change file, in bytes (1 MiB). A larger transaction is split into numbered parts
/// that are applied only when all parts are there.
pub const MAX_CHANGE_FILE_BYTES: usize = 1 << 20;

/// The most change files before the app asks for a checkpoint.
pub const MAX_CHANGE_FILES: usize = 100_000;

/// The longest id of a device, in bytes.
pub const MAX_DEVICE_ID_BYTES: usize = 64;

#[cfg(test)]
#[path = "limits_test.rs"]
mod limits_test;
