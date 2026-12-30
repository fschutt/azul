//! Per-app state shared across every window ([`AppShared`]).
//!
//! Stores app-wide runtime choices (light/dark mode via `CallbackInfo::set_mode`, locale via
//! `CallbackInfo::set_locale`, natural-scroll preference), process environment settings
//! ([`AppSettings`], read once at startup so lower layers never re-read the environment), and
//! GPU driver provisioning hooks. [`AppShared::seed_window`] applies all of these uniformly when
//! a new window is constructed.

use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc, Mutex, PoisonError,
};

use azul_core::{
    resources::{AppConfig, NaturalScroll},
    window::{DarkLightMode, OptionDarkLightMode},
};
use azul_css::accessibility::AccessibilityPreferences;
use azul_layout::{appenv::GpuProvisionHooks, window::LayoutWindow};

use crate::desktop::{
    app_settings::AppSettings,
    shell2::common::{
        compositor::AzBackend,
        gpu_trial::{GpuTrial, Verdict},
    },
    startup_timeline::StartupTimeline,
};

/// Shared app-wide state (mode, locale, natural-scroll preference, config flags, and GPU
/// provisioning hooks), cloned as `Arc<AppShared>` into each window (`CommonWindowState::app`).
#[derive(Debug)]
pub struct AppShared {
    /// The mode: `0` follows the desktop, `1` pins light, `2` pins dark.
    mode: AtomicU8,
    /// The language the app chose; `None` follows the system's.
    locale: Mutex<Option<String>>,
    /// The accessibility settings the app lays over what the system reports (its own size of the text).
    accessibility_override: Mutex<AccessibilityPreferences>,
    /// The platform's natural-scrolling preference: `0` unknown, `1` classic, `2` natural.
    system_natural_scroll: AtomicU8,
    /// `AppConfig::synthesize_pinch_from_ctrl_wheel`.
    synthesize_pinch_from_ctrl_wheel: bool,
    /// `AppConfig::expose_system_media_controls`.
    expose_system_media_controls: bool,
    /// The driver-provisioning entry points the CPU dialogs call, set for a running app only.
    gpu_provision: Option<GpuProvisionHooks>,
    /// Whether the last start of the app ended while its GPU renderer was made.
    gpu_trial: GpuTrial,
    /// What the environment asked of the app, read once at its start. An app that never read the
    /// process (a test, a tool) holds the empty environment's.
    settings: AppSettings,
    /// The marks of this app's start (`AZ_STARTUP=1`): shared with every window and worker thread
    /// of the app, off (and free) unless the settings asked.
    startup: Arc<StartupTimeline>,
    /// The components of the app (`AppConfig::component_libraries`), for a debug server that is started while the app runs.
    #[cfg(feature = "debug-server")]
    component_libraries: azul_core::xml::ComponentLibraryVec,
}

/// The startup timeline an app that was not handed one makes for itself: recording when its
/// settings ask for it, printing through the engine's own log.
fn startup_timeline_of(settings: &AppSettings) -> Arc<StartupTimeline> {
    Arc::new(
        StartupTimeline::new(
            settings.shell.startup_timeline,
            std::time::Instant::now(),
            None,
        )
        .with_sink(crate::desktop::shell2::common::log_gate::startup_line),
    )
}

/// `0` follows the desktop, `1` pins light, `2` pins dark.
const fn mode_code(mode: OptionDarkLightMode) -> u8 {
    match mode {
        OptionDarkLightMode::None => 0,
        OptionDarkLightMode::Some(DarkLightMode::Light) => 1,
        OptionDarkLightMode::Some(DarkLightMode::Dark) => 2,
    }
}

impl AppShared {
    /// Creates an [`AppShared`] purely from `config` with default environment settings and no
    /// platform queries (used by tests).
    #[must_use]
    pub fn new(config: &AppConfig) -> Self {
        Self::with_settings(config, AppSettings::default())
    }

    /// [`Self::new`] for an app whose environment asked for `settings` (a test of a window that
    /// must see a switch on, a host that reads its own source).
    #[must_use]
    pub fn with_settings(config: &AppConfig, settings: AppSettings) -> Self {
        let startup = startup_timeline_of(&settings);
        Self::with_startup(config, settings, startup)
    }

    /// [`Self::with_settings`] for an app whose start is already being timed (`App::create` made
    /// the timeline at its first line and marked the steps before the app existed).
    #[must_use]
    pub fn with_startup(
        config: &AppConfig,
        settings: AppSettings,
        startup: Arc<StartupTimeline>,
    ) -> Self {
        Self {
            mode: AtomicU8::new(mode_code(config.mode)),
            locale: Mutex::new(None),
            accessibility_override: Mutex::new(AccessibilityPreferences::default()),
            system_natural_scroll: AtomicU8::new(0),
            synthesize_pinch_from_ctrl_wheel: config.synthesize_pinch_from_ctrl_wheel,
            expose_system_media_controls: config.expose_system_media_controls,
            gpu_provision: None,
            gpu_trial: GpuTrial::that_remembers_nothing(),
            settings,
            startup,
            #[cfg(feature = "debug-server")]
            component_libraries: config.component_libraries.clone(),
        }
    }

    /// Creates an [`AppShared`] for a running app from [`Self::with_settings`], querying the
    /// system natural-scroll preference (when `NaturalScroll::System`) and GPU provisioning hooks.
    #[must_use]
    pub fn for_app(config: &AppConfig, settings: AppSettings) -> Self {
        let startup = startup_timeline_of(&settings);
        Self::for_app_with_startup(config, settings, startup)
    }

    /// [`Self::for_app`] for an app whose start is already being timed.
    #[must_use]
    pub fn for_app_with_startup(
        config: &AppConfig,
        settings: AppSettings,
        startup: Arc<StartupTimeline>,
    ) -> Self {
        let mut shared = Self::with_startup(config, settings, startup);
        if config.natural_scroll == NaturalScroll::System {
            shared.set_system_natural_scroll(
                crate::desktop::extra::natural_scroll::read_system_preference(),
            );
        }
        shared.gpu_provision = Some(gpu_provision_hooks());
        shared.gpu_trial =
            GpuTrial::of_this_program(crate::desktop::shader_cache::gpu_trial_dir().as_deref());
        shared
    }

    /// Asked by a window that would make a GPU renderer, before it touches the driver. A person
    /// who set `AZ_BACKEND` to the GPU gets it.
    pub fn may_try_the_gpu(&self) -> Verdict {
        if AzBackend::gpu_selected_by(self.settings.shell.backend.as_deref()) {
            return Verdict::TryTheGpu;
        }
        let verdict = self.gpu_trial.begin();
        if verdict == Verdict::DrawOnTheCpu {
            let why = "the last start of this app ended before its first picture";
            crate::plog_warn!("[GPU] the CPU draws: {why}");
            azul_layout::appenv::set_gpu_status(azul_layout::appenv::GpuStatus {
                verdict: format!("not tried: {why}"),
                ..Default::default()
            });
        }
        verdict
    }

    /// A window drew a picture with the GPU, or is done without one: the driver did not end the
    /// app.
    pub fn gpu_did_not_end_the_app(&self) {
        self.gpu_trial.passed();
    }

    /// What the environment asked of this app, read once at its start.
    #[must_use]
    pub const fn settings(&self) -> &AppSettings {
        &self.settings
    }

    /// The marks of this app's start (`AZ_STARTUP=1`): every layer marks on it, a mark of an app
    /// that did not ask is a test of a bool.
    #[must_use]
    pub fn startup(&self) -> &StartupTimeline {
        &self.startup
    }

    /// The same timeline as a handle a worker thread can keep.
    #[must_use]
    pub fn startup_handle(&self) -> Arc<StartupTimeline> {
        Arc::clone(&self.startup)
    }

    /// The components the app was started with, the built-in ones and its own, as a map of its own to look up and change.
    #[cfg(feature = "debug-server")]
    #[must_use]
    pub fn component_map(&self) -> azul_core::xml::ComponentMap {
        azul_core::xml::ComponentMap::from_libraries(&self.component_libraries)
    }

    /// The app's mode: `None` follows the desktop.
    #[must_use]
    pub fn mode(&self) -> OptionDarkLightMode {
        match self.mode.load(Ordering::Relaxed) {
            1 => OptionDarkLightMode::Some(DarkLightMode::Light),
            2 => OptionDarkLightMode::Some(DarkLightMode::Dark),
            _ => OptionDarkLightMode::None,
        }
    }

    /// The app chooses its mode (`CallbackInfo::set_mode`): every window built from now on starts
    /// in it, and the windows already open adopt it through their own trigger.
    pub fn set_mode(&self, mode: OptionDarkLightMode) {
        self.mode.store(mode_code(mode), Ordering::Relaxed);
    }

    /// The language the app chose; `None` follows the system's.
    #[must_use]
    pub fn locale(&self) -> Option<String> {
        self.locale
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The app chooses its language (`CallbackInfo::set_locale`; `None`, or an empty tag, goes
    /// back to the system's): a window built from now on starts in it.
    pub fn set_locale(&self, locale: Option<&str>) {
        let chosen = locale
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_string);
        *self.locale.lock().unwrap_or_else(PoisonError::into_inner) = chosen;
    }

    /// The accessibility settings the app lays over what the system reports; the fields it does not
    /// name are the system's.
    #[must_use]
    pub fn accessibility_override(&self) -> AccessibilityPreferences {
        *self.accessibility_override.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The app lays `preferences` over what the system reports
    /// (`CallbackInfo::set_accessibility_override`): a window built from now on starts with them,
    /// and the windows already open adopt them through their own trigger.
    pub fn set_accessibility_override(&self, preferences: AccessibilityPreferences) {
        *self.accessibility_override.lock().unwrap_or_else(PoisonError::into_inner) = preferences;
    }

    /// The platform's natural-scrolling preference, if one was read or reported: `Some(true)`
    /// natural, `Some(false)` classic.
    #[must_use]
    pub fn system_natural_scroll(&self) -> Option<bool> {
        match self.system_natural_scroll.load(Ordering::Relaxed) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    /// A backend reports the platform's natural-scrolling preference (Wayland does, with each
    /// pointer axis event): a window built from now on starts with it.
    pub fn set_system_natural_scroll(&self, natural: Option<bool>) {
        let code = match natural {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        self.system_natural_scroll.store(code, Ordering::Relaxed);
    }

    /// Whether Ctrl + wheel is a pinch (`AppConfig::synthesize_pinch_from_ctrl_wheel`).
    #[must_use]
    pub const fn synthesize_pinch_from_ctrl_wheel(&self) -> bool {
        self.synthesize_pinch_from_ctrl_wheel
    }

    /// Whether the app is registered with the platform as a media player
    /// (`AppConfig::expose_system_media_controls`).
    #[must_use]
    pub const fn expose_system_media_controls(&self) -> bool {
        self.expose_system_media_controls
    }

    /// Applies app-level environment settings, config options, GPU hooks, and current runtime
    /// choices (mode, locale, natural-scroll preference) to a newly constructed `LayoutWindow`.
    pub fn seed_window(&self, layout_window: &mut LayoutWindow, config: &AppConfig) {
        // What the environment asked of the layout engine (the solver's switches, the text's,
        // the traces), once for every window the app builds: before its first pass.
        layout_window.set_settings(self.settings.layout.clone());
        layout_window.set_app_localization(config);
        layout_window.set_app_settings(config);
        layout_window.set_app_e2e(config);
        layout_window.set_app_node_identity(config);
        layout_window.set_app_user_select(config);
        layout_window.gpu_provision = self.gpu_provision;
        layout_window.mode = self.mode();
        layout_window
            .scroll_manager
            .set_system_natural_scroll(self.system_natural_scroll());
        if let Some(locale) = self.locale() {
            let _ = layout_window.set_locale(&locale);
        }
    }
}

/// Function pointers for GPU driver provisioning (`video_codec::provision`), passed into
/// `azul-layout` dialogs without a reverse crate dependency. `check` inspects only;
/// `remediate` runs consent-gated `pkexec`-elevated repair.
fn gpu_provision_hooks() -> GpuProvisionHooks {
    GpuProvisionHooks {
        check: || {
            let c = crate::unified::video_codec::provision::VideoStartupCheck::run();
            azul_layout::appenv::GpuProvisionReport {
                hw_decode_ready: c.hw_decode_ready,
                boot_safe: c.boot_safe,
                can_remediate: c.can_remediate,
                needs_reboot: c.needs_reboot,
                summary: c.summary.as_str().to_string(),
                detail: c.detail.as_str().to_string(),
            }
        },
        remediate: |on_step| {
            let o = crate::unified::video_codec::provision::VideoStartupCheck::
                remediate_with_progress(on_step);
            azul_layout::appenv::GpuProvisionOutcome {
                ok: o.ok,
                reboot_required: o.reboot_required,
                message: o.message.as_str().to_string(),
            }
        },
    }
}

#[cfg(test)]
#[path = "app_shared_test.rs"]
mod app_shared_test;
