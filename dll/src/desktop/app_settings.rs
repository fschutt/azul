//! Process-wide environment configuration read once at startup into [`AppSettings`].
//!
//! `App::create` builds [`AppSettings`] from [`crate::env::ProcessEnv`] and stores it on
//! [`AppShared`](super::shell2::common::app_shared::AppShared); runtime env changes are ignored.
//! [`AppSettings::default`] uses [`NoEnv`] for tests and hosts without process env access.
//! [`AppShared::seed_window`](super::shell2::common::app_shared::AppShared::seed_window) applies
//! [`LayoutSettings`] to each window before its first pass, and `FontManager::with_settings`
//! receives the text group.

use azul_core::settings::CoreSettings;
use azul_css::{
    env::{EnvSource, NoEnv},
    settings::CssSettings,
};
use azul_layout::settings::LayoutSettings;

#[cfg(az_x11)]
use super::shell2::linux::linux_settings::LinuxSettings;
use super::{
    platform_settings::PlatformEnv, shell_settings::ShellSettings,
    webrender_settings::WebRenderSettings,
};

/// Everything the environment asks of an app, read once at its start.
// Not `Eq`: the settings of the layout engine hold values that are only `PartialEq`.
#[derive(Debug, Clone, PartialEq)]
pub struct AppSettings {
    /// The settings of azul-layout: the solver, the text, and the groups of the other clusters.
    pub layout: LayoutSettings,
    /// The app start and the platform shells.
    pub shell: ShellSettings,
    /// The WebRender path: the texture cache, the display-list translation, the transaction.
    pub webrender: WebRenderSettings,
    /// What azul-css asks of the environment: the rice mode, the theme and mode pins.
    pub css: CssSettings,
    /// What azul-core asks of the environment: the log filter, the profiling gate, the
    /// diagnostic dials, the default text anti-aliasing, the test hooks.
    pub core: CoreSettings,
    /// The platform lookups: the session, the desktop, the user's directories.
    pub platform: PlatformEnv,
    /// The Linux shell's switches (X11 and Wayland); where the X11 backend is built.
    #[cfg(az_x11)]
    pub linux: LinuxSettings,
    /// A program that packs itself (`AZ_BACKEND=App.sdt`): the lifter, the search path.
    #[cfg(feature = "web-package")]
    pub package: crate::web_package::package_settings::PackageSettings,
}

impl AppSettings {
    /// Parses settings from `env`; an empty source yields defaults.
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        let env: &dyn EnvSource = &super::shell_settings::WithAliases(env);
        Self {
            layout: LayoutSettings::from_lookup(env),
            shell: ShellSettings::from_lookup(env),
            webrender: WebRenderSettings::from_lookup(env),
            css: CssSettings::from_lookup(env),
            core: CoreSettings::from_lookup(env),
            platform: PlatformEnv::from_lookup(env),
            #[cfg(az_x11)]
            linux: LinuxSettings::from_lookup(env),
            #[cfg(feature = "web-package")]
            package: crate::web_package::package_settings::PackageSettings::from_lookup(env),
        }
    }

    /// These settings for the windows of a running app: the text settings of a screen
    /// ([`azul_layout::settings::TextSettings::for_screen`]: the optical sizes of a variable face
    /// are quantized unless `AZ_OPTICAL_SIZE_STEPS=0`). What [`Self::from_lookup`] returns is for
    /// a host that is not a screen (a test, a tool, a PDF writer): the exact optical size.
    #[must_use]
    pub fn for_screens(mut self, env: &dyn EnvSource) -> Self {
        self.layout.text = self.layout.text.for_screen(env);
        self
    }

    /// These settings for an app that asks for the debug server `server` in its own config: whose scenarios it runs.
    ///
    /// - The scenario of `AZ_E2E` is the person's own, they named the file.
    /// - An app that wants a key for its server (`AzBuilder`) is a tool of a person, who also runs the tests of projects that others made.
    /// - Every other app talks to the developer who started it with `AZ_DEBUG`.
    #[must_use]
    pub fn for_server(mut self, server: &azul_core::resources::RemoteControlConfig) -> Self {
        if self.shell.e2e_script.is_some() || !server.require_key {
            self.layout = self.layout.for_own_scenarios();
        }
        self
    }

    /// Installs `azul-css` and `azul-core` environment settings globally (first install wins).
    ///
    /// Called by `App::create` before the first log record, or first thing in child test processes.
    pub fn install_libraries(&self) {
        self.css.install();
        self.core.install();
    }
}

impl Default for AppSettings {
    /// The empty environment's.
    fn default() -> Self {
        Self::from_lookup(&NoEnv)
    }
}

#[cfg(test)]
#[path = "app_settings_test.rs"]
mod tests;
