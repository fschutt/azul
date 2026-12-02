//! Cross-platform system tray / status icon dispatch (`azul_core::tray`).
//!
//! Each `TrayIcon` wraps one backend handle: Windows (`Shell_NotifyIconW` + `HMENU`, re-registered
//! on `TaskbarCreated`), macOS (`NSStatusItem` + `NSMenu`), or Linux (`org.kde.StatusNotifierItem` +
//! `com.canonical.dbusmenu` over D-Bus, re-registered on watcher `NameOwnerChanged`; optional on
//! desktops like vanilla GNOME without a watcher).
//!
//! Menu-item callbacks are drained via [`pump_tray`]; icon clicks, scroll events, and menu items
//! without direct callbacks are queued into `TrayEvents` and routed to `TrayIconData::callback`
//! by [`take_tray_deliveries`].

use azul_core::tray::{TrayEvent, TrayIconData};
use azul_layout::managers::tray_event::{self as events, TrayDelivery};

use crate::desktop::process_app;

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
mod linux;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "windows")]
use windows as platform;

/// Why a tray icon could not be created or updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayError {
    /// No tray host exists on this desktop (e.g., vanilla GNOME without `StatusNotifierWatcher`);
    /// expected environment behavior, so apps should handle missing trays gracefully.
    Unavailable,
    /// The OS refused the call.
    Platform(String),
    /// This build has no tray backend for the target (web, android, ios).
    Unsupported,
}

impl core::fmt::Display for TrayError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unavailable => write!(
                f,
                "no system tray is available on this desktop (on GNOME this usually means the \
                 AppIndicator extension is not installed)"
            ),
            Self::Platform(m) => write!(f, "system tray error: {m}"),
            Self::Unsupported => write!(f, "system tray is not supported on this platform"),
        }
    }
}

/// Posts a tray event from a platform callback into `TrayEvents`, recovering poisoned locks and
/// dropping events if the queue is full or no `App` services are registered.
pub(crate) fn queue_tray_event(ev: TrayEvent) {
    if let Some(services) = process_app::services() {
        let _ = services.tray.queue_tray_event(ev);
    }
}

/// Take everything queued since the last call, unrouted. The run loops use
/// [`take_tray_deliveries`], which calls this.
#[must_use]
pub fn drain_tray_events() -> Vec<TrayEvent> {
    process_app::services().map_or_else(Vec::new, |services| services.tray.drain_tray_events())
}

/// Drains queued tray events and routes them to the live tray's `callback` (dropping events
/// when no live tray or callback is registered so the mailbox does not grow unbounded).
#[must_use]
pub fn take_tray_deliveries() -> Vec<TrayDelivery> {
    let queued = drain_tray_events();
    if queued.is_empty() {
        return Vec::new();
    }
    let callback = LIVE_TRAY.with(|c| {
        let mut callback = azul_core::menu::OptionCoreMenuCallback::None;
        if let Ok(live) = c.try_borrow() {
            if let Some(tray) = &*live {
                callback = tray.data().callback.clone();
            }
        }
        callback
    });
    if callback.as_ref().is_none() {
        crate::plog_debug!(
            "[tray] {} tray event(s) dropped: the tray has no callback \
             (TrayIconData::with_callback)",
            queued.len()
        );
    }
    events::route_tray_events(queued, &callback)
}

thread_local! {
    /// Live tray icon owned on the event-loop thread (`TrayIcon` is not `Send` on macOS because
    /// `NSStatusItem` is main-thread-only).
    static LIVE_TRAY: core::cell::RefCell<Option<TrayIcon>> =
        const { core::cell::RefCell::new(None) };
}

/// Installs the tray icon configured via `App::set_tray` once icons and app context are ready;
/// logs failures (such as a desktop without `StatusNotifierWatcher`) instead of aborting startup.
pub fn install_tray(
    data: TrayIconData,
    provider: &azul_core::icon::SharedIconProvider,
    font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
) {
    match TrayIcon::new(data, provider, font_manager) {
        Ok(t) => {
            LIVE_TRAY.with(|c| *c.borrow_mut() = Some(t));
            crate::plog_info!("[tray] system tray icon installed");
        }
        Err(e) => {
            // Always log installation failures so missing trays are diagnosable.
            crate::plog_warn!("[tray] could not install the system tray icon: {e}");
        }
    }
}

/// Is a tray icon currently installed? (The Linux loops no longer bound their
/// park on this: the tray's D-Bus socket is in their wait set through
/// `desktop::loop_waker`.)
#[must_use]
pub fn has_live_tray() -> bool {
    LIVE_TRAY.with(|c| c.borrow().is_some())
}

/// Per-iteration tray pump draining menu clicks into the mailbox and returning menu-item
/// callbacks for execution against a window.
#[must_use]
pub fn pump_tray() -> Vec<azul_core::menu::CoreMenuCallback> {
    LIVE_TRAY.with(|c| {
        c.borrow_mut()
            .as_mut()
            .map(TrayIcon::pump)
            .unwrap_or_default()
    })
}

/// Renders a named icon spec to an RGBA bitmap at `size_px`, returning `None` if no provider is
/// registered or the spec fails to resolve (distinguished from blank bitmaps).
pub(crate) fn render_named_icon(
    spec: &str,
    size_px: u32,
    provider: &azul_core::icon::SharedIconProvider,
    font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
) -> Option<azul_layout::tray_icon::RenderedIcon> {
    azul_layout::tray_icon::render_icon_to_rgba(
        spec,
        size_px,
        provider,
        &azul_css::system::SystemStyle::default(),
        None,
        font_manager,
    )
}

/// Live system-tray icon handle; dropping it removes the icon (on macOS, `NSStatusBar` does not
/// retain status items, so ownership keeps the icon visible).
#[derive(Debug)]
pub struct TrayIcon {
    #[cfg(any(
        target_os = "windows",
        target_os = "macos",
        all(target_os = "linux", not(target_arch = "wasm32"))
    ))]
    inner: platform::PlatformTray,
    data: TrayIconData,
}

impl TrayIcon {
    /// Returns `true` if the system can display a tray icon (always true on Windows/macOS; on
    /// Linux requires both `org.kde.StatusNotifierWatcher` ownership and a registered host).
    #[must_use]
    pub fn is_available() -> bool {
        #[cfg(any(
            target_os = "windows",
            target_os = "macos",
            all(target_os = "linux", not(target_arch = "wasm32"))
        ))]
        {
            platform::is_available()
        }
        #[cfg(not(any(
            target_os = "windows",
            target_os = "macos",
            all(target_os = "linux", not(target_arch = "wasm32"))
        )))]
        {
            false
        }
    }

    /// Create and show the tray icon.
    ///
    /// # Errors
    /// [`TrayError::Unavailable`] when no tray exists (see [`Self::is_available`]),
    /// [`TrayError::Unsupported`] on a target with no backend.
    pub fn new(
        data: TrayIconData,
        provider: &azul_core::icon::SharedIconProvider,
        font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
    ) -> Result<Self, TrayError> {
        #[cfg(any(
            target_os = "windows",
            target_os = "macos",
            all(target_os = "linux", not(target_arch = "wasm32"))
        ))]
        {
            let inner = platform::PlatformTray::new(&data, provider, font_manager)?;
            Ok(Self { inner, data })
        }
        #[cfg(not(any(
            target_os = "windows",
            target_os = "macos",
            all(target_os = "linux", not(target_arch = "wasm32"))
        )))]
        {
            let _ = (data, provider, font_manager);
            Err(TrayError::Unsupported)
        }
    }

    /// Replaces the tray icon's full state (icon, tooltip, status, menu) atomically so Linux SNI
    /// can serve `GetLayout` consistently and emit per-property `New*` signals.
    ///
    /// # Errors
    /// Propagates platform update errors.
    pub fn update(
        &mut self,
        data: TrayIconData,
        provider: &azul_core::icon::SharedIconProvider,
        font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
    ) -> Result<(), TrayError> {
        #[cfg(any(
            target_os = "windows",
            target_os = "macos",
            all(target_os = "linux", not(target_arch = "wasm32"))
        ))]
        {
            self.inner
                .update(&self.data, &data, provider, font_manager)?;
        }
        self.data = data;
        Ok(())
    }

    /// The state last successfully applied.
    #[must_use]
    pub const fn data(&self) -> &TrayIconData {
        &self.data
    }

    /// Per-iteration work. On macOS this drains menu clicks that belong to this
    /// tray out of the process-wide menu-action queue.
    #[must_use]
    pub fn pump(&mut self) -> Vec<azul_core::menu::CoreMenuCallback> {
        #[cfg(any(
            target_os = "windows",
            target_os = "macos",
            all(target_os = "linux", not(target_arch = "wasm32"))
        ))]
        {
            return self.inner.pump();
        }
        #[cfg(not(any(
            target_os = "windows",
            target_os = "macos",
            all(target_os = "linux", not(target_arch = "wasm32"))
        )))]
        Vec::new()
    }
}
