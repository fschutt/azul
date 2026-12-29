//! What the computer the app runs on is called: "This Mac", "This PC", "This computer".
//!
//! One place for every app: a Mac is no PC, and nobody calls a Linux machine one either.

use azul_storage::key::System;

/// The kind of computer, as its owner calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Computer {
    /// macOS.
    Mac,
    /// Windows.
    Pc,
    /// Android and iOS: a phone or a tablet.
    Device,
    /// Linux and every other system.
    Other,
}

impl Computer {
    /// The kind of computer this program was built for.
    #[must_use]
    pub const fn here() -> Self {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            return Self::Device;
        }
        match System::here() {
            System::Macos => Self::Mac,
            System::Windows => Self::Pc,
            System::Linux => Self::Other,
        }
    }

    /// The key of its name in the words of the kit: "This Mac" ("Dieser Mac").
    #[must_use]
    pub const fn name_key(self) -> &'static str {
        match self {
            Self::Mac => "kit-this-mac",
            Self::Pc => "kit-this-pc",
            Self::Device => "kit-this-device",
            Self::Other => "kit-this-computer",
        }
    }
}

#[cfg(test)]
#[path = "this_computer_test.rs"]
mod tests;
