//! The address of the debug server this process runs: api.json's `RemoteControlConfig::running_address`.
//!
//! The same call answers on every target. Where the library has no debug server (a lean build, a phone,
//! the web), it answers `None`, and so does a desktop library built without the `debug-server` feature:
//! an app that needs the server finds out here, not by a connection that is refused.

/// `http://127.0.0.1:<port>/` of the running debug server; `None` when no debug server runs. When the
/// app's config asked for a key (`RemoteControlConfig::require_key`), each call makes a new link with
/// `?enter=<word>`: it works once, and for one minute, so ask for it when the person opens or copies it.
#[cfg(az_desktop)]
#[must_use]
pub fn running_address() -> azul_css::OptionString {
    crate::desktop::shell2::common::debug_server::debug_server_address()
}

/// A target without the desktop shells (the web, the stub builds) has no debug server.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[must_use]
pub fn running_address() -> azul_css::OptionString {
    azul_css::OptionString::None
}
