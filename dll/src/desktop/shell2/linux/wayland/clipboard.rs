//! Wayland clipboard integration.
//!
//! Uses native `wl_data_device` and `zwp_primary_selection_v1` first; when the compositor
//! advertises no selection, falls back to the X11 backend's clipboard worker (`x11/clipboard.rs`)
//! so XWayland access stays off the UI thread.
//!
//! `sync_clipboard` (called from `wayland/mod.rs`) commits pending changes after callbacks.
//! Because each window opens its own `wl_display` connection, [`route_selection`] resolves the
//! originating window's seat, data device, and input serial.

use rich_clipboard::{ClipboardItem, ClipboardPayload, Flavor, Platform};

use super::super::super::common::debug_server::LogCategory;
use crate::{
    desktop::shell2::linux::registry::LinuxWindowId, log_debug, log_info, log_warn, plog_info,
};

/// Read clipboard text, routing to `asking` via [`route_selection`] when specified.
pub fn get_clipboard_content(asking: Option<LinuxWindowId>) -> Option<String> {
    read_from_clipboard(asking).ok()
}

// Native wl_data_device clipboard

/// Payload currently offered on the native Wayland selection (`Some` while we own it).
///
/// Stores the full multi-flavor [`ClipboardPayload`] (unlike X11's single-target fallback) so
/// `wl_data_source.offer` can advertise rich formats (`text/rtf`, `text/html`, `text/plain`) and
/// `events::data_source_send` serves whichever MIME type the peer selects; cleared on cancellation.
static NATIVE_COPY: std::sync::Mutex<Option<ClipboardPayload>> = std::sync::Mutex::new(None);

/// Bytes to serve for `mime` while owning the selection, matched by resolved [`Flavor`] so
/// aliases like `UTF8_STRING` or `text/plain` serve `text/plain;charset=utf-8` bytes.
pub(super) fn native_copy_bytes(mime: &str) -> Option<Vec<u8>> {
    let guard = NATIVE_COPY.lock().ok()?;
    let payload = guard.as_ref()?;
    let want = Flavor::from_mime(mime);
    payload
        .items()
        .iter()
        .find(|i| Flavor::from_mime(&i.native) == want)
        .map(|i| i.bytes.clone())
}

/// Every mime type to advertise for the selection we are about to take.
pub(super) fn native_copy_mimes() -> Vec<String> {
    let Ok(guard) = NATIVE_COPY.lock() else {
        return Vec::new();
    };
    let Some(payload) = guard.as_ref() else {
        return Vec::new();
    };
    let mut mimes: Vec<String> = payload.items().iter().map(|i| i.native.clone()).collect();
    // The pre-MIME spellings every older toolkit and terminal still asks for.
    // Advertised only alongside real plain text, and served through the
    // flavor match in `native_copy_bytes`.
    if payload
        .items()
        .iter()
        .any(|i| Flavor::from_mime(&i.native) == Flavor::PlainText)
    {
        for legacy in ["UTF8_STRING", "text/plain"] {
            if !mimes.iter().any(|m| m == legacy) {
                mimes.push(legacy.to_owned());
            }
        }
    }
    mimes
}

/// Plain-text view of [`NATIVE_COPY`] served to callers requesting a string.
pub(super) fn native_copy_text() -> Option<String> {
    let guard = NATIVE_COPY.lock().ok()?;
    let payload = guard.as_ref()?;
    rich_clipboard::decode_payload(payload)
        .ok()?
        .plain_text()
        .map(str::to_owned)
}

/// Do we still hold a payload for a selection we took?
pub(super) fn owns_native_copy() -> bool {
    NATIVE_COPY.lock().is_ok_and(|g| g.is_some())
}

/// Clears [`NATIVE_COPY`] after selection ownership loss (source cancelled).
pub(super) fn clear_native_copy() {
    if let Ok(mut g) = NATIVE_COPY.lock() {
        *g = None;
    }
}

// --- Which window's seat a clipboard request belongs to ---

/// Live Wayland window metadata for selection routing (`wl_seat`, `wl_data_device`, and
/// `last_input_serial` are per-`wl_display` connection and validated by compositors).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SeatWindow {
    /// Registry key (`wl_surface` pointer, matching `PlatformWindow::registry_window_id`).
    pub id: LinuxWindowId,
    /// Does this window hold its seat's keyboard focus?
    pub focused: bool,
    /// The most recent pointer-button / key-press serial this window saw.
    pub last_input_serial: u32,
}

/// Select the window whose seat owns a clipboard request, avoiding unstable `HashMap` iteration order:
/// 1. The explicit `asking` window if still live;
/// 2. Otherwise the focused window (highest `last_input_serial`, lowest `id` tie-break);
/// 3. Otherwise the window with the highest `last_input_serial` (lowest `id` tie-break).
pub(super) fn route_selection(
    asking: Option<LinuxWindowId>,
    windows: &[SeatWindow],
) -> Option<LinuxWindowId> {
    if let Some(id) = asking {
        if windows.iter().any(|w| w.id == id) {
            return Some(id);
        }
    }
    // Newest input first; the lowest id breaks a dead heat, so the answer is
    // deterministic rather than whatever the registry's `HashMap` yielded.
    windows
        .iter()
        .filter(|w| w.focused)
        .max_by_key(|w| (w.last_input_serial, std::cmp::Reverse(w.id)))
        .or_else(|| {
            windows
                .iter()
                .max_by_key(|w| (w.last_input_serial, std::cmp::Reverse(w.id)))
        })
        .map(|w| w.id)
}

/// Snapshot of live Wayland windows for [`route_selection`], excluding `skip` during teardown.
fn seat_windows(skip: Option<LinuxWindowId>) -> Vec<SeatWindow> {
    use crate::desktop::shell2::linux::{registry, LinuxWindow};

    let mut candidates: Vec<SeatWindow> = Vec::new();
    for id in registry::get_all_window_ids() {
        if Some(id) == skip {
            continue;
        }
        let Some(ptr) = (unsafe { registry::get_window(id) }) else {
            continue;
        };
        if let LinuxWindow::Wayland(w) = unsafe { &*ptr } {
            candidates.push(SeatWindow {
                id,
                focused: w.common.current_window_state().window_focused,
                last_input_serial: w.last_input_serial,
            });
        }
    }
    candidates
}

/// Run `f` on the [`WaylandWindow`] chosen by [`route_selection`] (valid on the main thread
/// during event dispatch).
fn with_wayland_window<R>(
    asking: Option<LinuxWindowId>,
    f: impl FnOnce(&mut super::WaylandWindow) -> R,
) -> Option<R> {
    use crate::desktop::shell2::linux::{registry, LinuxWindow};

    let candidates = seat_windows(None);
    let chosen = route_selection(asking, &candidates)?;
    let ptr = unsafe { registry::get_window(chosen) }?;
    match unsafe { &mut *ptr } {
        LinuxWindow::Wayland(w) => Some(f(w)),
        LinuxWindow::X11(_) => None,
    }
}

/// Write string to Wayland clipboard
pub(crate) fn write_to_clipboard(
    asking: Option<LinuxWindowId>,
    text: &str,
) -> Result<(), ClipboardError> {
    let payload = rich_clipboard::encode(
        &rich_clipboard::RichItem::Text(text.to_owned()),
        Platform::Unix,
    )
    .map_err(|_| ClipboardError::WriteFailed)?;
    write_payload(asking, &payload).map_err(|_| ClipboardError::WriteFailed)
}

/// Publish all payload flavors to the Wayland selection, logging a warning if falling back to
/// plain-text-only XWayland drops rich flavors.
pub(crate) fn write_payload(
    asking: Option<LinuxWindowId>,
    payload: &ClipboardPayload,
) -> Result<(), ClipboardError> {
    // Try native `wl_data_device` first (pure Wayland); park the payload and claim selection using
    // the asking window's data device and serial so peers pull flavors via `data_source_send`.
    if let Ok(mut g) = NATIVE_COPY.lock() {
        *g = Some(payload.clone());
    }
    if with_wayland_window(asking, |w| w.wayland_set_selection()) == Some(true) {
        log_debug!(
            LogCategory::Resources,
            "[Wayland Clipboard] native wl_data_source selection taken, offering {} flavor(s)",
            payload.len()
        );
        return Ok(());
    }
    clear_native_copy();
    xwayland_write_fallback(payload)
}

/// XWayland write fallback delegated to `x11/clipboard.rs` worker to avoid UI-thread X round trips.
fn xwayland_write_fallback(payload: &ClipboardPayload) -> Result<(), ClipboardError> {
    let text = rich_clipboard::decode_payload(payload)
        .ok()
        .and_then(|item| item.plain_text().map(str::to_owned))
        .ok_or(ClipboardError::WriteFailed)?;
    if payload.len() > 1 {
        log_warn!(
            LogCategory::Resources,
            "[Wayland Clipboard] no compositor selection — falling back to XWayland, which \
             carries plain text only. {} of {} flavor(s) will not be published.",
            payload.len() - 1,
            payload.len()
        );
    }
    super::super::x11::clipboard::write_to_clipboard(&text).map_err(|_| ClipboardError::WriteFailed)
}

/// Read all clipboard flavors, answering locally when we own the selection to avoid blocking the
/// single-threaded event loop in `receive()`.
pub(crate) fn read_payload(asking: Option<LinuxWindowId>) -> Option<ClipboardPayload> {
    if let Ok(guard) = NATIVE_COPY.lock() {
        if let Some(payload) = guard.as_ref() {
            return Some(payload.clone());
        }
    }
    if let Some(Some(payload)) = with_wayland_window(asking, |w| w.read_wayland_selection_payload())
    {
        return Some(payload);
    }
    // XWayland fallback: single-flavor, on the X11 worker.
    super::super::x11::clipboard::read_payload()
}

/// Like [`write_payload`], acting directly on `window` to avoid a second `&mut` borrow through the registry.
pub(crate) fn write_payload_on(
    window: &mut super::WaylandWindow,
    payload: &ClipboardPayload,
) -> Result<(), ClipboardError> {
    if let Ok(mut g) = NATIVE_COPY.lock() {
        *g = Some(payload.clone());
    }
    if window.wayland_set_selection() {
        return Ok(());
    }
    xwayland_write_fallback(payload)
}

/// The same as [`read_payload`], on a window the caller already holds. See
/// [`write_payload_on`] for why that matters.
pub(crate) fn read_payload_on(window: &mut super::WaylandWindow) -> Option<ClipboardPayload> {
    if let Ok(guard) = NATIVE_COPY.lock() {
        if let Some(payload) = guard.as_ref() {
            return Some(payload.clone());
        }
    }
    if let Some(payload) = window.read_wayland_selection_payload() {
        return Some(payload);
    }
    super::super::x11::clipboard::read_payload()
}

/// Read string from Wayland clipboard
fn read_from_clipboard(asking: Option<LinuxWindowId>) -> Result<String, ClipboardError> {
    // Answer locally when owning the selection to avoid deadlocking the single-threaded event loop.
    if let Some(text) = native_copy_text() {
        return Ok(text);
    }
    // Native path: another client's offer, received through a pipe.
    if let Some(Some(text)) = with_wayland_window(asking, |w| w.read_wayland_selection()) {
        return Ok(text);
    }

    // XWayland fallback on the X11 clipboard worker (bounded by `PASTE_UI_DEADLINE`).
    super::super::x11::clipboard::get_clipboard_content().ok_or(ClipboardError::ReadFailed)
}

// One offer, one transfer

/// Pipe transfer abstraction over `wl_data_offer` (`OfferPipe` in production, stub in tests).
pub(super) trait OfferTransport {
    /// Ask the source for `mime` and return what came down the pipe. Empty on
    /// any failure: a source is under no obligation to answer.
    fn receive(&mut self, mime: &str) -> Vec<u8>;
}

/// The real transport: `wl_data_offer.receive` into a pipe, drained on the
/// Wayland transfer worker with a UI-thread deadline
/// (`events::receive_offer_bytes`).
pub(super) struct OfferPipe<'a> {
    pub window: &'a super::WaylandWindow,
    pub offer: *mut super::defines::wl_data_offer,
}

impl OfferTransport for OfferPipe<'_> {
    fn receive(&mut self, mime: &str) -> Vec<u8> {
        unsafe { super::events::receive_offer_bytes(self.window, self.offer, mime) }
    }
}

/// Pick the single best MIME type to request from `offered` by [`Flavor::read_rank`] (richest first,
/// preserving offer order on ties and skipping unsupported or metadata-only types).
pub(super) fn best_offered_mime(offered: &[String]) -> Option<&str> {
    offered
        .iter()
        .filter(|m| {
            let flavor = Flavor::from_mime(m.as_str());
            flavor.is_content() && !matches!(flavor, Flavor::Other(_))
        })
        .min_by_key(|m| Flavor::from_mime(m.as_str()).read_rank())
        .map(String::as_str)
}

/// Read a clipboard offer using a single `wl_data_offer.receive` transfer for the highest-ranked MIME type.
///
/// Pipe setup runs on the event-loop thread, while draining runs on `azul-wayland-transfer` bounded
/// by `events::PASTE_UI_DEADLINE`. Returns `None` if no supported flavor is offered or the transfer
/// yields empty bytes (falling back to the plain-text read).
pub(super) fn read_offer_payload(
    offered: &[String],
    transport: &mut impl OfferTransport,
) -> Option<ClipboardPayload> {
    let mime = best_offered_mime(offered)?;
    let bytes = transport.receive(mime);
    if bytes.is_empty() {
        return None;
    }
    let mut payload = ClipboardPayload::new(Platform::Unix);
    payload.push(ClipboardItem::new(mime, bytes));
    Some(payload)
}

/// Clipboard read/write failure modes for the Wayland backend.
#[derive(Debug)]
pub(crate) enum ClipboardError {
    /// Neither the native selection nor the XWayland fallback took the text.
    WriteFailed,
    /// Neither the native compositor selection nor XWayland returned content.
    ReadFailed,
}

// Selection lifetime across windows and process exit

/// Tracks whether the compositor advertises `zwlr_data_control_manager_v1` or
/// `ext_data_control_manager_v1` (observed only, not bound, since clients are not clipboard managers).
static DATA_CONTROL_SEEN: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

/// Record compositor advertisement of `zwlr_data_control_manager_v1` or `ext_data_control_manager_v1`.
pub(super) fn note_global(interface: &str) {
    if matches!(
        interface,
        "zwlr_data_control_manager_v1" | "ext_data_control_manager_v1"
    ) {
        if let Ok(mut g) = DATA_CONTROL_SEEN.lock() {
            *g = true;
        }
    }
}

/// Hand clipboard ownership to a surviving Wayland window when the owning window closes.
///
/// Each window holds an independent `wl_display` connection; when the last window closes, logs
/// whether a data-control clipboard manager can persist the selection (Wayland has no ICCCM
/// `SAVE_TARGETS` handoff).
pub(super) fn hand_off_selection(closing: LinuxWindowId) {
    use crate::desktop::shell2::linux::{registry, LinuxWindow};

    if !owns_native_copy() {
        return;
    }
    let candidates = seat_windows(Some(closing));
    let Some(heir) = route_selection(None, &candidates) else {
        // Last window closing: persistence past process exit depends on an external clipboard manager.
        if DATA_CONTROL_SEEN.lock().is_ok_and(|g| *g) {
            log_debug!(
                LogCategory::Resources,
                "[Wayland Clipboard] last window closed while owning the selection — a \
                 data-control clipboard manager is present and can keep it"
            );
        } else {
            log_info!(
                LogCategory::Resources,
                "[Wayland Clipboard] last window closed while owning the selection, and this \
                 compositor advertises no clipboard-manager protocol — the selection dies with \
                 this process. Wayland has no SAVE_TARGETS handoff; a clipboard manager is what \
                 makes a copy outlive the app."
            );
        }
        clear_native_copy();
        return;
    };
    let took = unsafe { registry::get_window(heir) }
        .map(|ptr| match unsafe { &mut *ptr } {
            LinuxWindow::Wayland(w) => w.wayland_set_selection(),
            LinuxWindow::X11(_) => false,
        })
        .unwrap_or(false);
    plog_info!(
        "[wl-clipboard] selection handed from closing window {} to window {}: {}",
        closing,
        heir,
        took
    );
}

// --- Native primary selection (middle-click paste) ---

/// Text offered on the native Wayland primary selection while owned by this process.
static NATIVE_PRIMARY: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The text served to pasting clients while we own the primary selection.
pub(super) fn native_primary_text() -> Option<String> {
    NATIVE_PRIMARY.lock().ok().and_then(|g| g.clone())
}

/// Primary-selection ownership lost.
pub(super) fn clear_native_primary() {
    if let Ok(mut g) = NATIVE_PRIMARY.lock() {
        *g = None;
    }
}

/// Claim the primary selection (`PRIMARY`) without modifying `CLIPBOARD`.
///
/// Takes `window` directly rather than routing through the registry so the originating pointer
/// seat is used without creating a second `&mut` borrow.
pub(super) fn write_to_primary(
    window: &mut super::WaylandWindow,
    text: &str,
) -> Result<(), ClipboardError> {
    if let Ok(mut g) = NATIVE_PRIMARY.lock() {
        *g = Some(text.to_owned());
    }
    if window.wayland_set_primary_selection() {
        return Ok(());
    }
    // Clear cached text if claiming failed so future middle-clicks do not serve stale local data.
    clear_native_primary();

    // Compositor lacks `zwp_primary_selection_v1` (GNOME < 42): fall back to XWayland via the X11 worker.
    super::super::x11::clipboard::write_to_primary(text).map_err(|_| ClipboardError::WriteFailed)
}

/// Read the primary selection (middle-click paste), answering locally when owned to avoid
/// deadlocking the single-threaded event loop; takes `window` directly like [`write_to_primary`].
pub(super) fn get_primary_content(window: &mut super::WaylandWindow) -> Option<String> {
    if let Some(text) = native_primary_text() {
        return Some(text);
    }
    if let Some(text) = window.read_wayland_primary_selection() {
        return Some(text);
    }
    // XWayland fallback for `PRIMARY` when the compositor lacks `zwp_primary_selection_v1`.
    super::super::x11::clipboard::get_primary_content()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: LinuxWindowId, focused: bool, last_input_serial: u32) -> SeatWindow {
        SeatWindow {
            id,
            focused,
            last_input_serial,
        }
    }

    /// An explicit `asking` window takes priority over focused or most-recently-active windows.
    #[test]
    fn the_window_that_asked_owns_the_request() {
        let a = win(10, true, 900);
        let b = win(20, false, 5);
        assert_eq!(route_selection(Some(20), &[a, b]), Some(20));
        assert_eq!(route_selection(Some(10), &[b, a]), Some(10));
        // An id that is no longer live falls through rather than answering
        // with a window that is not there.
        assert_eq!(route_selection(Some(999), &[a, b]), Some(10));
    }

    /// Without an explicit `asking` window, prefers keyboard focus and then newest input serial (never hash order).
    #[test]
    fn an_anonymous_request_follows_focus_then_the_last_input() {
        let stale = win(10, false, 900);
        let focused = win(20, true, 5);
        assert_eq!(route_selection(None, &[stale, focused]), Some(20));
        assert_eq!(route_selection(None, &[focused, stale]), Some(20));

        // No window focused: select the window with the most recent input serial.
        let recent = win(30, false, 901);
        assert_eq!(route_selection(None, &[stale, recent]), Some(30));
        assert_eq!(route_selection(None, &[recent, stale]), Some(30));

        // Deterministic on a dead heat, rather than hash-ordered.
        assert_eq!(
            route_selection(None, &[win(30, false, 0), win(10, false, 0)]),
            Some(10)
        );
        assert_eq!(
            route_selection(None, &[win(10, false, 0), win(30, false, 0)]),
            Some(10)
        );

        assert_eq!(route_selection(None, &[]), None);
        assert_eq!(route_selection(Some(10), &[]), None);
    }

    /// Verifies that reading an offer performs only one transfer for the highest-ranked flavor.
    #[test]
    fn one_offer_costs_one_transfer() {
        struct Counting {
            asked: Vec<String>,
        }
        impl OfferTransport for Counting {
            fn receive(&mut self, mime: &str) -> Vec<u8> {
                self.asked.push(mime.to_owned());
                b"{\\rtf1}".to_vec()
            }
        }

        let offered: Vec<String> = [
            "text/plain;charset=utf-8",
            "UTF8_STRING",
            "STRING",
            "TEXT",
            "text/html",
            "text/rtf",
            "image/png",
            "application/x-libreoffice-internal",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();

        let mut transport = Counting { asked: Vec::new() };
        let payload =
            read_offer_payload(&offered, &mut transport).expect("the source answered with bytes");

        assert_eq!(
            transport.asked,
            vec!["text/rtf".to_owned()],
            "a paste must cost ONE pipe transfer, for the richest flavor on offer"
        );
        assert_eq!(payload.len(), 1);
    }

    /// The flavor picked is the one the decoder ranks highest, and ties keep
    /// the source's own ordering.
    #[test]
    fn the_transferred_mime_is_the_richest_on_offer() {
        let pick = |mimes: &[&str]| {
            let owned: Vec<String> = mimes.iter().map(|s| (*s).to_owned()).collect();
            best_offered_mime(&owned).map(str::to_owned)
        };

        assert_eq!(pick(&["text/plain", "text/html"]), Some("text/html".into()));
        assert_eq!(pick(&["text/html", "text/rtf"]), Some("text/rtf".into()));
        assert_eq!(
            pick(&["text/plain", "text/uri-list"]),
            Some("text/uri-list".into())
        );
        // Two spellings of one flavor: the source's order decides, and it is
        // still one transfer.
        assert_eq!(
            pick(&["UTF8_STRING", "text/plain;charset=utf-8"]),
            Some("UTF8_STRING".into())
        );
        // Unsupported offers do not initiate a transfer.
        assert_eq!(pick(&["application/x-vendor-blob"]), None);
        assert_eq!(pick(&[]), None);
    }

    /// A source that never answers costs one transfer, not a retry per
    /// flavor: the caller's plain-text read is the only second chance.
    #[test]
    fn a_silent_source_still_costs_one_transfer() {
        struct Silent {
            asked: usize,
        }
        impl OfferTransport for Silent {
            fn receive(&mut self, _mime: &str) -> Vec<u8> {
                self.asked += 1;
                Vec::new()
            }
        }
        let offered: Vec<String> = ["text/rtf", "text/html", "text/plain"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let mut transport = Silent { asked: 0 };
        assert!(read_offer_payload(&offered, &mut transport).is_none());
        assert_eq!(transport.asked, 1);
    }

    /// Only the two clipboard-manager protocols count as "something can keep
    /// this selection alive".
    #[test]
    fn only_data_control_counts_as_a_clipboard_manager() {
        note_global("wl_data_device_manager");
        note_global("zwp_primary_selection_device_manager_v1");
        assert!(
            !DATA_CONTROL_SEEN.lock().is_ok_and(|g| *g),
            "an ordinary selection global is not a clipboard manager"
        );
        note_global("zwlr_data_control_manager_v1");
        assert!(DATA_CONTROL_SEEN.lock().is_ok_and(|g| *g));
    }

    /// Strip comments and the test module from `source` so contract checks inspect code only.
    fn code_of(source: &str) -> String {
        source
            .split_once("mod tests {")
            .map_or(source, |(before, _)| before)
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// This module's own code.
    fn clipboard_code() -> String {
        code_of(include_str!("clipboard.rs"))
    }

    /// Stripped `WaylandWindow` source checked against clipboard policy tests.
    fn wayland_window_code() -> String {
        code_of(include_str!("mod.rs"))
    }

    /// Verifies that clipboard requests route to the asking window's `wl_display` connection and serial.
    #[test]
    fn a_clipboard_request_is_routed_to_the_window_that_asked() {
        let code = clipboard_code();
        assert!(
            code.contains("route_selection("),
            "the clipboard has no window router: a copy or a paste still goes out on whichever \
             window the registry happened to enumerate first"
        );
        assert!(
            !code.contains("return Some(f(w));"),
            "a window is still being returned from INSIDE the registry walk — that IS the \
             first-window-wins bug"
        );
        assert!(
            code.contains("asking: Option<LinuxWindowId>"),
            "the clipboard entry points must be able to name the window that asked"
        );
    }

    /// Verifies that pasting transfers only the single highest-ranked MIME type (`read_offer_payload`).
    #[test]
    fn a_paste_transfers_exactly_one_mime_type() {
        assert!(
            !wayland_window_code().contains("for mime in &offered"),
            "the paste path still opens one pipe per advertised mime type"
        );
        assert!(
            clipboard_code().contains("fn read_offer_payload("),
            "the one-transfer paste policy must live behind a seam that is testable without a \
             compositor"
        );
    }

    /// Verifies selection handoff on window close and passive detection of `zwlr_data_control_manager_v1`
    /// / `ext_data_control_manager_v1` (Wayland has no ICCCM `SAVE_TARGETS` handoff).
    #[test]
    fn the_selection_outlives_the_window_and_names_its_successor() {
        let code = clipboard_code();
        assert!(
            code.contains("fn hand_off_selection("),
            "closing the window that owns the selection must hand it to a surviving window"
        );
        assert!(
            code.contains("zwlr_data_control_manager_v1")
                && code.contains("ext_data_control_manager_v1"),
            "the clipboard-manager protocols must at least be NOTICED, so the app can say \
             whether the selection is able to outlive it"
        );
        assert!(
            !code.contains("wl_registry_bind"),
            "binding data-control would make this toolkit a second clipboard manager"
        );
    }

    /// Verifies no synchronous `x11_clipboard` `.load()`/`.store()` calls remain on the Wayland UI path.
    #[test]
    fn nothing_here_talks_to_x11_synchronously() {
        // Scan code only so comment text does not trigger false positives.
        let body = clipboard_code();

        for blocking in ["x11_clipboard::Clipboard", ".load(", ".store("] {
            assert!(
                !body.contains(blocking),
                "`{blocking}` is back on the Wayland UI thread — route it through \
                 x11::clipboard's worker instead"
            );
        }
        for fallback in [
            "x11::clipboard::get_clipboard_content",
            "x11::clipboard::write_to_clipboard",
            "x11::clipboard::get_primary_content",
            "x11::clipboard::write_to_primary",
        ] {
            assert!(
                body.contains(fallback),
                "the XWayland fallback `{fallback}` must still exist, just off the UI thread"
            );
        }
    }
}
