//! The views of the forge layer (the pictures are in `design/forge`). Every view is a function
//! of a view state that returns a `Dom`; the app that embeds the views owns the state, the worker
//! threads and the windows. Nothing here calls a network: the data comes from `azul-forge`.
//!
//! - [`ago`]: "2 hours ago", "yesterday", "3 weeks ago", from two times.
//! - [`errors`]: the sentence for each way a call can fail.
//! - [`strip`]: the source strip, the one line that says where the data comes from.
//! - [`tabs`]: the repository's tabs with their counts.

#![forbid(unsafe_code)]

pub mod ago;
pub mod errors;
mod l10n;
pub mod strip;
pub mod tabs;

pub use l10n::{register, EN, DE};

#[cfg(test)]
mod l10n_test;
