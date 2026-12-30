//! What this program says about itself to a storage.

use azlin_client::{ClientVersion, Platform};

/// The version of `azdrive`. A storage can refuse one that is too old.
#[must_use]
pub fn version() -> ClientVersion {
    // Cargo writes these three, and each is a number.
    let number = |text: &str| text.parse().unwrap_or(0);
    ClientVersion::new(
        number(env!("CARGO_PKG_VERSION_MAJOR")),
        number(env!("CARGO_PKG_VERSION_MINOR")),
        number(env!("CARGO_PKG_VERSION_PATCH")),
    )
}

/// The system that it runs on.
#[must_use]
pub const fn platform() -> Platform {
    if cfg!(windows) {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Linux
    }
}
