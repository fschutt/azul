//! Wayland clipboard integration.
//!
//! Uses native `wl_data_device` and `zwp_primary_selection_v1` first; when the compositor
//! advertises no selection, falls back to the X11 backend's clipboard worker (`x11/clipboard.rs`)
//! so XWayland access stays off the UI thread.
//!
//! `sync_clipboard` (called from `wayland/mod.rs`) commits pending changes after callbacks.
//! Because each window opens its own `wl_display` connection, [`route_selection`] resolves the
//! originating window's seat, data device, and input serial.

use std::sync::{Mutex, MutexGuard, PoisonError};

use azul_layout::managers::clipboard::CopyReceipt;
use rich_clipboard::{ClipboardItem, ClipboardPayload, Flavor, Platform};

use super::super::super::common::{
    clipboard::{bytes_offered_as, offered_names, ClipboardCopy, Published, Secrecy},
    debug_server::LogCategory,
};
use crate::{
    desktop::shell2::linux::registry::LinuxWindowId, log_debug, log_info, log_warn, plog_info,
};

/// Read clipboard text, routing to `asking` via [`route_selection`] when specified.
pub fn get_clipboard_content(asking: Option<LinuxWindowId>) -> Option<String> {
    read_from_clipboard(asking).ok()
}

// Native wl_data_device clipboard

/// The object that offers one copy to the compositor: a `wl_data_source` or a `zwp_primary_selection_source_v1`.
///
/// Every copy makes a new one. libwayland delivers messages only for objects that still exist, and no two of them have the
/// same address, whichever window they belong to: so the address names the copy that a message is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SourceId(usize);

impl SourceId {
    /// The object behind a pointer that libwayland gave out. A null pointer is the name of no copy.
    pub(super) fn of<T>(source: *mut T) -> Self {
        Self(source as usize)
    }

    /// The receipt of the copy that this object offers ([`Published::NotYet`]).
    const fn receipt(self) -> CopyReceipt {
        CopyReceipt(self.0 as u64)
    }
}

/// What became of the attempt to take a selection.
#[must_use = "what nobody offers must not stay here for the next paste"]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Claim {
    /// The compositor was asked, and this object offers the copy.
    Taken(SourceId),
    /// The window has no data device or no input serial yet, or the object could not be made.
    NotTaken,
}

/// Who offers a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offerer {
    Source(SourceId),
    /// The source went with its window, and no other window could take the copy over. A paste in this process still gets it: a
    /// text that was cut is nowhere else. No message about it can come any more, so [`Parked::selection_is`] ends it.
    Nobody,
    /// The same, and since then the compositor has said that the selection is empty.
    NobodyAndEmpty,
}

/// What one source offers.
struct Offered<T> {
    by: Offerer,
    what: T,
}

/// The copy that this process offers, for the programs that will ask for it. All windows share it, and each window hears from the
/// compositor on a connection of its own.
///
/// A copy is kept only together with the source that offers it, and a message about a source reaches only the copy of that
/// source. Example: a person copies in window A and then cuts in window B. Now the compositor tells A that its source is
/// `cancelled`. That is about the text of A, and the text of B, which is nowhere else any more, stays.
struct Parked<T> {
    offered: Mutex<Option<Offered<T>>>,
    /// What the compositor has said about the last copy. It outlives the copy: a copy that was refused is gone.
    said: Mutex<Option<Said>>,
}

/// What the compositor has said about the copy of `source`. `set_selection` has no answer of its own, but the window with the
/// keyboard is told every new selection, also our own.
#[derive(Debug, Clone, Copy)]
struct Said {
    source: SourceId,
    outcome: Published,
}

impl<T> Parked<T> {
    const fn empty() -> Self {
        Self {
            offered: Mutex::new(None),
            said: Mutex::new(None),
        }
    }

    /// The lock also after a panic elsewhere: the value is replaced as a whole and is never half written.
    fn lock(&self) -> MutexGuard<'_, Option<Offered<T>>> {
        self.offered.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `what` is offered by `by` from now on. The copy from before is gone, and with it what its source could still say.
    fn put(&self, by: SourceId, what: T) {
        *self.lock() = Some(Offered {
            by: Offerer::Source(by),
            what,
        });
        *self.said() = Some(Said {
            source: by,
            outcome: Published::NotYet(by.receipt()),
        });
    }

    fn said(&self) -> MutexGuard<'_, Option<Said>> {
        self.said.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The compositor has said `outcome` about the copy of `source`. Its first word counts: a copy that was taken and is
    /// replaced by another program later was still taken.
    fn note(&self, source: SourceId, outcome: Published) {
        if let Some(said) = self.said().as_mut() {
            if said.source == source && said.outcome == Published::NotYet(source.receipt()) {
                said.outcome = outcome;
            }
        }
    }

    /// What the compositor has said about the copy with this receipt.
    fn outcome(&self, receipt: CopyReceipt) -> Published {
        match self.said().as_ref() {
            Some(said) if said.source.receipt() == receipt => said.outcome,
            // Another copy took its place before the compositor said anything about it.
            Some(_) | None => Published::NotKnown,
        }
    }

    /// Nobody offers a copy any more.
    fn forget(&self) {
        *self.lock() = None;
    }

    /// The compositor cancelled `source`. A copy of another source stays.
    ///
    /// When it had not said yet that it took the copy, it never did.
    fn cancelled(&self, source: SourceId) {
        self.note(source, Published::Refused);
        let mut held = self.lock();
        if held
            .as_ref()
            .is_some_and(|offered| offered.by == Offerer::Source(source))
        {
            *held = None;
        }
    }

    /// The window of `source` closes, and its copy is offered by nobody from here on.
    fn left_by(&self, source: SourceId) {
        if let Some(offered) = self
            .lock()
            .as_mut()
            .filter(|offered| offered.by == Offerer::Source(source))
        {
            offered.by = Offerer::Nobody;
        }
    }

    /// The compositor names the selection of now. A copy that nobody offers any more ends when it is the one of another program.
    /// The news about our own can still be on the way to another window, so `is_ours` compares.
    fn selection_is(&self, now: Selection<'_>, is_ours: impl Fn(&T, &[String]) -> bool) {
        let mut held = self.lock();
        let Some(offered) = held.as_mut() else {
            return;
        };
        match (offered.by, now) {
            (Offerer::Source(source), Selection::Offers(names)) if is_ours(&offered.what, names) => {
                self.note(source, Published::Done);
            }
            // Its `cancelled` comes.
            (Offerer::Source(_), _) => {}
            (Offerer::Nobody | Offerer::NobodyAndEmpty, Selection::Empty) => {
                offered.by = Offerer::NobodyAndEmpty;
            }
            (Offerer::Nobody, Selection::Offers(names)) if is_ours(&offered.what, names) => {}
            (Offerer::Nobody | Offerer::NobodyAndEmpty, Selection::Offers(_)) => *held = None,
        }
    }

    /// Looks at the copy, for a paste inside this process.
    fn read<R>(&self, look: impl FnOnce(&T) -> Option<R>) -> Option<R> {
        self.lock().as_ref().and_then(|offered| look(&offered.what))
    }

    /// Looks at the copy for a program that asks `source` for it. `None` when `source` offers another copy than the one that is
    /// here now.
    fn read_from<R>(&self, source: SourceId, look: impl FnOnce(&T) -> Option<R>) -> Option<R> {
        self.lock()
            .as_ref()
            .filter(|offered| offered.by == Offerer::Source(source))
            .and_then(|offered| look(&offered.what))
    }

    /// The source that offers the copy.
    fn source(&self) -> Option<SourceId> {
        match self.lock().as_ref()?.by {
            Offerer::Source(source) => Some(source),
            Offerer::Nobody | Offerer::NobodyAndEmpty => None,
        }
    }
}

/// What the compositor says about the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Selection<'a> {
    /// There is none.
    Empty,
    /// One that is offered under these names.
    Offers(&'a [String]),
}

/// The compositor told a window what the selection is now.
pub(super) fn selection_is(now: Selection<'_>) {
    NATIVE_COPY.selection_is(now, |payload, names| offered_names(payload) == names);
}

/// What became of the copy with this receipt, as far as the compositor has said it by now.
pub(crate) fn copy_outcome(receipt: CopyReceipt) -> Published {
    NATIVE_COPY.outcome(receipt)
}

/// The copy on the native Wayland selection, `Some` while we own it.
///
/// Stores the full multi-flavor [`ClipboardPayload`] (unlike X11's single-target fallback) so
/// `wl_data_source.offer` can advertise rich formats (`text/rtf`, `text/html`, `text/plain`) and
/// `events::data_source_send` serves whichever MIME type the peer selects.
static NATIVE_COPY: Parked<ClipboardPayload> = Parked::empty();

/// Bytes for a program that asks `source` for `mime` ([`bytes_offered_as`]).
pub(super) fn native_copy_bytes(source: SourceId, mime: &str) -> Option<Vec<u8>> {
    NATIVE_COPY.read_from(source, |payload| {
        bytes_offered_as(payload, mime).map(<[u8]>::to_vec)
    })
}

/// Plain-text view of [`NATIVE_COPY`] served to callers requesting a string.
pub(super) fn native_copy_text() -> Option<String> {
    NATIVE_COPY.read(|payload| {
        rich_clipboard::decode_payload(payload)
            .ok()?
            .plain_text()
            .map(str::to_owned)
    })
}

/// The compositor cancelled `source`: the copy it offered is over, and no other one.
pub(super) fn copy_cancelled(source: SourceId) {
    NATIVE_COPY.cancelled(source);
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
    /// The source with which this window last offered a copy.
    pub source: SourceId,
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
                source: SourceId::of(w.clipboard_source),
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

/// Puts `copy` on the Wayland selection with every flavour, or on the X11 clipboard when the compositor gives no selection.
pub(crate) fn write_copy(asking: Option<LinuxWindowId>, copy: &ClipboardCopy) -> Published {
    let claim = |payload: &ClipboardPayload| {
        with_wayland_window(asking, |w| w.wayland_set_selection(payload)).unwrap_or(Claim::NotTaken)
    };
    publish(&NATIVE_COPY, copy, claim, xwayland_write_fallback)
}

/// Like [`write_copy`], acting directly on `window` to avoid a second `&mut` borrow through the registry.
pub(crate) fn write_copy_on(window: &mut super::WaylandWindow, copy: &ClipboardCopy) -> Published {
    let claim = |payload: &ClipboardPayload| window.wayland_set_selection(payload);
    publish(&NATIVE_COPY, copy, claim, xwayland_write_fallback)
}

/// Claims the selection with `claim` and keeps `copy` in `parked` for the programs that will ask its source for it
/// (`data_source_send`). Without a selection the copy goes the `other_way`.
///
/// The mark of a secret is one of the flavours, so it is offered with the others.
fn publish(
    parked: &Parked<ClipboardPayload>,
    copy: &ClipboardCopy,
    claim: impl FnOnce(&ClipboardPayload) -> Claim,
    other_way: impl FnOnce(&ClipboardCopy) -> Published,
) -> Published {
    match claim(copy.payload()) {
        Claim::Taken(source) => {
            parked.put(source, copy.payload().clone());
            log_debug!(
                LogCategory::Resources,
                "[Wayland Clipboard] native wl_data_source selection taken: {:?}",
                copy
            );
            // `set_selection` has no answer. A compositor that takes it tells the window with the keyboard the new selection,
            // and one that refuses it cancels the source ([`copy_outcome`]).
            Published::NotYet(source.receipt())
        }
        Claim::NotTaken => {
            let published = other_way(copy);
            match published {
                // The new copy is elsewhere. A paste must not be answered with the one from before.
                Published::Done | Published::Unmarked | Published::NotKnown | Published::NotYet(_) => {
                    parked.forget();
                }
                // Nothing took its place. The one from before may be a text that was cut and is nowhere else.
                Published::Refused => {}
            }
            published
        }
    }
}

/// XWayland write fallback delegated to `x11/clipboard.rs` worker to avoid UI-thread X round trips.
fn xwayland_write_fallback(copy: &ClipboardCopy) -> Published {
    let flavours = copy.payload().len();
    match copy.secrecy() {
        Secrecy::Ordinary if flavours > 1 => log_warn!(
            LogCategory::Resources,
            "[Wayland Clipboard] no compositor selection — falling back to XWayland, which \
             carries plain text only. {} of {} flavor(s) will not be published.",
            flavours - 1,
            flavours
        ),
        // A secret goes there with every flavour, for its mark is one of them.
        Secrecy::Ordinary | Secrecy::Secret => {}
    }
    super::super::x11::clipboard::write_copy(copy)
}

/// Read all clipboard flavors, answering locally when we own the selection to avoid blocking the
/// single-threaded event loop in `receive()`.
pub(crate) fn read_payload(asking: Option<LinuxWindowId>) -> Option<ClipboardPayload> {
    if let Some(payload) = NATIVE_COPY.read(|payload| Some(payload.clone())) {
        return Some(payload);
    }
    if let Some(Some(payload)) = with_wayland_window(asking, |w| w.read_wayland_selection_payload())
    {
        return Some(payload);
    }
    // XWayland fallback: single-flavor, on the X11 worker.
    super::super::x11::clipboard::read_payload()
}

/// The same as [`read_payload`], on a window the caller already holds. See
/// [`write_copy_on`] for why that matters.
pub(crate) fn read_payload_on(window: &mut super::WaylandWindow) -> Option<ClipboardPayload> {
    if let Some(payload) = NATIVE_COPY.read(|payload| Some(payload.clone())) {
        return Some(payload);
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

/// Whether a window that stays open offers the copy itself.
fn is_offered_by_one_of(source: SourceId, windows: &[SeatWindow]) -> bool {
    windows.iter().any(|w| w.source == source)
}

/// Hand clipboard ownership to a surviving Wayland window when the owning window closes.
///
/// The copy of a window that stays open is left alone: a claim for it with the older serial of a third window may be cancelled at
/// once, and the copy would go with it.
///
/// Each window holds an independent `wl_display` connection; when the last window closes, logs
/// whether a data-control clipboard manager can persist the selection (Wayland has no ICCCM
/// `SAVE_TARGETS` handoff).
pub(super) fn hand_off_selection(closing: LinuxWindowId) {
    use crate::desktop::shell2::linux::{registry, LinuxWindow};

    let Some(source) = NATIVE_COPY.source() else {
        return;
    };
    let candidates = seat_windows(Some(closing));
    if is_offered_by_one_of(source, &candidates) {
        return;
    }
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
        NATIVE_COPY.forget();
        return;
    };
    let Some(payload) = NATIVE_COPY.read(|payload| Some(payload.clone())) else {
        return;
    };
    let claim = unsafe { registry::get_window(heir) }
        .map(|ptr| match unsafe { &mut *ptr } {
            LinuxWindow::Wayland(w) => w.wayland_set_selection(&payload),
            LinuxWindow::X11(_) => Claim::NotTaken,
        })
        .unwrap_or(Claim::NotTaken);
    match claim {
        Claim::Taken(source) => NATIVE_COPY.put(source, payload),
        // Other programs cannot have it any more. A paste inside this process still can, until one of them copies something.
        Claim::NotTaken => NATIVE_COPY.left_by(source),
    }
    plog_info!(
        "[wl-clipboard] selection handed from closing window {} to window {}: {:?}",
        closing,
        heir,
        claim
    );
}

// --- Native primary selection (middle-click paste) ---

/// The text on the native Wayland primary selection, `Some` while we own it. Kept like [`NATIVE_COPY`].
static NATIVE_PRIMARY: Parked<String> = Parked::empty();

/// The selected text, for a middle click inside this process.
pub(super) fn native_primary_text() -> Option<String> {
    NATIVE_PRIMARY.read(|text| Some(text.clone()))
}

/// The selected text for a program that asks `source` for it.
pub(super) fn native_primary_text_of(source: SourceId) -> Option<String> {
    NATIVE_PRIMARY.read_from(source, |text| Some(text.clone()))
}

/// The compositor cancelled `source`: the selected text it offered is over, and no other one.
pub(super) fn primary_cancelled(source: SourceId) {
    NATIVE_PRIMARY.cancelled(source);
}

/// Claim the primary selection (`PRIMARY`) without modifying `CLIPBOARD`.
///
/// Takes `window` directly rather than routing through the registry so the originating pointer
/// seat is used without creating a second `&mut` borrow.
pub(super) fn write_to_primary(
    window: &mut super::WaylandWindow,
    text: &str,
) -> Result<(), ClipboardError> {
    match window.wayland_set_primary_selection() {
        Claim::Taken(source) => {
            NATIVE_PRIMARY.put(source, text.to_owned());
            Ok(())
        }
        Claim::NotTaken => {
            // The new text goes another way. A middle click must not be answered with the one from before.
            NATIVE_PRIMARY.forget();
            // Compositor lacks `zwp_primary_selection_v1` (GNOME < 42): fall back to XWayland via the X11 worker.
            super::super::x11::clipboard::write_to_primary(text)
                .map_err(|_| ClipboardError::WriteFailed)
        }
    }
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
            source: SourceId(0),
        }
    }

    fn copy_of(text: &str) -> ClipboardCopy {
        let content = azul_layout::managers::selection::ClipboardContent {
            plain_text: text.into(),
            ..Default::default()
        };
        ClipboardCopy::of(&content).expect("a text can be encoded")
    }

    /// The bytes that a program gets which asks `source` for plain text.
    fn plain_from(parked: &Parked<ClipboardPayload>, source: SourceId) -> Option<Vec<u8>> {
        parked.read_from(source, |payload| {
            bytes_offered_as(payload, "text/plain;charset=utf-8").map(<[u8]>::to_vec)
        })
    }

    /// The compositor gave the selection to `source`, and nobody has to go another way.
    fn publish_from(parked: &Parked<ClipboardPayload>, text: &str, source: SourceId) -> Published {
        publish(
            parked,
            &copy_of(text),
            |_| Claim::Taken(source),
            |_| panic!("the selection was taken"),
        )
    }

    /// Two windows of one app. A person copies in A and then cuts in B, and only now the message arrives that the source of A is
    /// cancelled. It took the text of B with it, which was deleted from its document and was nowhere else any more.
    #[test]
    fn an_old_cancelled_of_window_a_leaves_the_text_that_window_b_cut() {
        let (a, b) = (SourceId(0xa0), SourceId(0xb0));
        let parked = Parked::empty();

        assert_eq!(publish_from(&parked, "copied in A", a), Published::NotYet(a.receipt()));
        assert_eq!(plain_from(&parked, a).as_deref(), Some(&b"copied in A"[..]));

        assert_eq!(publish_from(&parked, "cut in B", b), Published::NotYet(b.receipt()));
        parked.cancelled(a);
        assert_eq!(plain_from(&parked, b).as_deref(), Some(&b"cut in B"[..]));
        // Who still asks the source of A does not get what was copied after it, which may be a password.
        assert_eq!(plain_from(&parked, a), None);

        // Another program copied: now it is about the text of B.
        parked.cancelled(b);
        assert_eq!(plain_from(&parked, b), None);
    }

    /// What an app hears of its copy: the compositor told the window with the keyboard our own selection, or it cancelled the
    /// source before that.
    ///
    /// Mutation: no `note` in `selection_is`: "taken" is red; none in `cancelled`: "refused" is red.
    #[test]
    fn a_copy_is_answered_by_the_next_word_of_the_compositor() {
        let names = |text: &str| offered_names(copy_of(text).payload());
        let is_ours =
            |payload: &ClipboardPayload, offered: &[String]| offered_names(payload) == offered;
        let other = ["image/png".to_owned()];
        let (first, second) = (SourceId(0xa4), SourceId(0xa5));

        let parked = Parked::empty();
        let waits = publish_from(&parked, "copied", first);
        assert_eq!(parked.outcome(first.receipt()), waits, "not a word yet");
        // The news about the copy of another program was still on the way.
        parked.selection_is(Selection::Offers(&other), is_ours);
        assert_eq!(parked.outcome(first.receipt()), waits);
        parked.selection_is(Selection::Offers(&names("copied")), is_ours);
        assert_eq!(parked.outcome(first.receipt()), Published::Done, "taken");
        // Another program copies a second later: ours was taken all the same.
        parked.cancelled(first);
        assert_eq!(parked.outcome(first.receipt()), Published::Done);

        let _ = publish_from(&parked, "copied again", second);
        assert_eq!(parked.outcome(first.receipt()), Published::NotKnown, "the older copy is over");
        parked.cancelled(second);
        assert_eq!(parked.outcome(second.receipt()), Published::Refused, "refused");
    }

    /// The compositor gives no selection for a second copy. When the X11 clipboard does not take it either, the text that was
    /// cut before stays; when it does, a paste must not give the older text.
    #[test]
    fn a_refused_copy_leaves_the_text_that_was_cut_before() {
        let source = SourceId(0xa3);
        let parked = Parked::empty();
        assert_eq!(publish_from(&parked, "cut", source), Published::NotYet(source.receipt()));

        let second =
            |x11: Published| publish(&parked, &copy_of("second"), |_| Claim::NotTaken, |_| x11);
        assert_eq!(second(Published::Refused), Published::Refused);
        assert_eq!(plain_from(&parked, source).as_deref(), Some(&b"cut"[..]));

        assert_eq!(second(Published::Done), Published::Done);
        assert_eq!(plain_from(&parked, source), None);
    }

    /// A window with a copy closes, and no other window can take the copy over. A paste in the app gives it, until another program
    /// copies something. The app kept its old text for ever.
    ///
    /// Mutation: no `left_by`: the last assertion is red.
    #[test]
    fn a_copy_that_nobody_offers_ends_with_the_next_one() {
        let (closed, names) = (SourceId(0xa2), |text: &str| {
            offered_names(copy_of(text).payload())
        });
        let is_ours =
            |payload: &ClipboardPayload, offered: &[String]| offered_names(payload) == offered;
        let pasted = |parked: &Parked<ClipboardPayload>| parked.read(|_| Some(())).is_some();
        let other = ["image/png".to_owned()];

        for empty_in_between in [false, true] {
            let parked = Parked::empty();
            assert_eq!(publish_from(&parked, "cut", closed), Published::NotYet(closed.receipt()));
            // Another program copies while the window is open: `cancelled` says so, and only that.
            parked.selection_is(Selection::Offers(&other), is_ours);
            assert!(pasted(&parked));

            parked.left_by(closed);
            assert_eq!(parked.source(), None);
            // The news about our own copy was still on the way to another window.
            parked.selection_is(Selection::Offers(&names("cut")), is_ours);
            assert!(pasted(&parked), "a text that was cut is nowhere else");
            if empty_in_between {
                parked.selection_is(Selection::Empty, is_ours);
                assert!(pasted(&parked));
                // Our source is gone for certain now, so the same names are those of another azul app.
                parked.selection_is(Selection::Offers(&names("cut")), is_ours);
            } else {
                parked.selection_is(Selection::Offers(&other), is_ours);
            }
            assert!(!pasted(&parked), "empty in between: {empty_in_between}");
        }
    }

    /// The same for selected text and the middle click.
    #[test]
    fn an_old_cancelled_of_window_a_leaves_the_text_selected_in_window_b() {
        let (a, b) = (SourceId(0xa1), SourceId(0xb1));
        let primary: Parked<String> = Parked::empty();
        primary.put(a, "selected in A".to_owned());
        primary.put(b, "selected in B".to_owned());

        primary.cancelled(a);
        assert_eq!(
            primary.read(|text| Some(text.clone())).as_deref(),
            Some("selected in B")
        );
        assert_eq!(primary.read_from(a, |text| Some(text.clone())), None);

        primary.cancelled(b);
        assert_eq!(primary.read(|text| Some(text.clone())), None);
    }

    /// Closing a third window does not touch the copy of a window that stays open.
    #[test]
    fn a_copy_changes_hands_only_when_its_own_window_closes() {
        let mut owner = win(10, false, 7);
        owner.source = SourceId(0xb2);
        let other = win(20, true, 9);
        assert!(is_offered_by_one_of(owner.source, &[other, owner]));
        assert!(!is_offered_by_one_of(owner.source, &[other]));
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
            "x11::clipboard::write_copy",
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
