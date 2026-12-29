//! Quarantine marks for what comes from the drive. A file that came down gets the system's
//! "downloaded from elsewhere" mark, unless this device made its content itself
//! ([`super::made_here`]), so the system checks it before it runs: `com.apple.quarantine` on macOS (Gatekeeper),
//! the `Zone.Identifier` stream ("Mark of the Web") on Windows (SmartScreen). Linux has no such
//! check, so nothing is set there. The mark itself is `azul_storage::quarantine` (AzDrive's own
//! Open and Download set it too).
//!
//! The mark goes on after the download is renamed in and before the pass reports it. A file
//! that cannot be marked (a disk without extended attributes) is still synced; the pass lists
//! that once as a warning.

pub use azul_storage::quarantine::{
    is_marked, macos_value, mark, mark_downloaded, supported, AGENT, ZONE_IDENTIFIER,
};
