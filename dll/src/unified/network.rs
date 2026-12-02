//! Temporary compatibility re-exports of `NetworkState` and `NetworkKind` from
//! [`crate::unified::sensors`] until external `api.json` consumers migrate.

#[cfg(any(target_arch = "wasm32", feature = "cabi_internal"))]
pub use super::sensors::{NetworkKind, NetworkState};
