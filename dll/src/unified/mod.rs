//! Target-stable handle definitions for `extra::*` features.
//!
//! Re-exports real desktop types when `az_desktop` is enabled; on `wasm32` and in
//! `az_engine_stubs` builds, provides layout-identical `#[repr(C)]` stubs so C-ABI
//! transmutes compile and fail gracefully at runtime.
//! `api.json` `external` paths target `azul_dll::unified::<mod>::<Type>`.

pub mod app;
pub mod audio;
pub mod auth_session;
pub mod capability;
/// The desktop's state, polled (the app in front, the pointer, the lock): api.json's `sensor` module.
pub mod desktop_state;
pub mod iroh;
pub mod keyring;
pub mod map;
pub mod network;
/// Passkeys (WebAuthn L3: create, get with PRF, cancel, capabilities): api.json's `passkey` module.
/// Compiled where the engine crates are (a desktop, wasm, the engine stubs); a `link-dynamic` app
/// reaches it through the generated bindings.
#[cfg(any(az_desktop, az_engine_stubs, target_arch = "wasm32"))]
pub mod passkey;
pub mod pdf;
pub mod power;
/// Where the debug server of this process listens (api.json's `RemoteControlConfig::running_address`).
pub mod remote_control;
/// The device-state readings (power, battery, network) beside the motion sensors: api.json's `sensor`
/// module.
pub mod sensors;
/// The system's speech (said aloud, heard): api.json's `speech` module.
pub mod speech;
pub mod sqlite;
/// The Sync SDK: api.json's `storage` module. The classes are in the crate `azlin-storage-sdk`.
#[cfg(any(az_desktop, az_engine_stubs, target_arch = "wasm32"))]
pub mod storage;
pub mod video_codec;
pub mod webtransport;
pub mod zip;
