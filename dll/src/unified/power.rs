//! Compatibility re-export of [`crate::unified::sensors::PowerState`].
//!
//! Kept for one release while `api.json` external paths migrate to
//! `azul_dll::unified::sensors::PowerState`.

#[cfg(any(target_arch = "wasm32", feature = "cabi_internal"))]
pub use super::sensors::PowerState;
