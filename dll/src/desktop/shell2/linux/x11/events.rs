//! X11 event handling, state-diffing dispatch, XIM input method support, and keysym mapping.
//!
//! Translates X11 events into `WindowState` diffs (matching the cross-platform shell2 pipeline),
//! supports inline/over-the-spot/rooted XIM preedit, and provides `keysym_to_virtual_keycode()`
//! (shared with Wayland).

use std::{
    cell::{Cell, RefCell},
    ffi::{c_char, c_ulong, c_void, CStr, CString},
    rc::Rc,
};

use azul_core::{
    callbacks::Update,
    dom::{DomId, NodeId},
    events::{EventFilter, MouseButton, ProcessEventResult},
    geom::{LogicalPosition, PhysicalPosition},
    hit_test::{FullHitTest, HitTest},
    window::{CursorPosition, VirtualKeyCode},
};
use azul_layout::managers::{hover::InputPointId, webview::WebViewPointer};

use super::{
    super::{super::common::debug_server::LogCategory, common::compose::ComposeAction},
    defines::*,
    dlopen::Xlib,
    X11Window,
};
use crate::{
    desktop::shell2::common::event::{
        scrollbar_stops_the_button_event, PlatformWindow, BUTTON_STATE_LEFT,
        BUTTON_STATE_MIDDLE, BUTTON_STATE_NONE, BUTTON_STATE_RIGHT,
    },
    log_debug, log_error, log_info, log_trace, log_warn,
};

/// Pixels per discrete X11 scroll tick (button 4/5). X11 scroll events are
/// unitless discrete steps; this constant converts them to pixel deltas for
/// the scroll physics system.
pub(super) const X11_SCROLL_TICK_PIXELS: f32 =
    crate::desktop::shell2::common::event::WHEEL_SCROLL_PIXELS_PER_LINE;

// IME Support (X Input Method)

/// Negotiated XIM preedit/status input style selected at input-context creation:
/// - `Callbacks`: inline preedit rendered by the app via XIM draw callbacks.
/// - `OverTheSpot`: floating IM window positioned via `XNSpotLocation`.
/// - `Rooted`: IM renders in its own window without app spot positioning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ImeStyle {
    Callbacks,
    OverTheSpot,
    Rooted,
}

/// Preedit state populated synchronously by XIM callbacks during `XFilterEvent` on the main
/// thread and drained by `ImeManager::drain_preedit`.
pub(super) struct ImePreeditSink {
    /// Current preedit string. `None` means no active composition.
    pub text: RefCell<Option<String>>,
    /// Caret offset (in characters) within the preedit string.
    pub caret: Cell<i32>,
    /// Set by callbacks, cleared by `ImeManager::drain_preedit`.
    pub dirty: Cell<bool>,
}

impl ImePreeditSink {
    fn new() -> Self {
        Self {
            text: RefCell::new(None),
            caret: Cell::new(0),
            dirty: Cell::new(false),
        }
    }
}

pub(super) struct ImeManager {
    xlib: Rc<Xlib>,
    xim: XIM,
    xic: XIC,
    pub(super) style: ImeStyle,
    /// Heap-allocated so `XIMCallback::client_data` pointers stay valid across `ImeManager` moves.
    sink: Box<ImePreeditSink>,
}

impl ImeManager {
    pub(super) fn new(xlib: &Rc<Xlib>, display: *mut Display, window: Window) -> Option<Self> {
        unsafe {
            // Set the locale. This is crucial for XIM to work correctly.
            let locale = CString::new("").unwrap();
            (xlib.XSetLocaleModifiers)(locale.as_ptr());

            let xim = (xlib.XOpenIM)(
                display,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if xim.is_null() {
                log_warn!(
                    LogCategory::Input,
                    "[X11 IME] Could not open input method. IME will not be available."
                );
                return None;
            }

            // Prefer inline callbacks for contenteditable preedit, falling back to OverTheSpot
            // (`Position`) and then Rooted (`Nothing`).
            let mut styles_ptr: *mut XIMStyles = std::ptr::null_mut();
            let _ = (xlib.XGetIMValues)(
                xim,
                XN_QUERY_INPUT_STYLE.as_ptr() as *const i8,
                &mut styles_ptr as *mut *mut XIMStyles,
                std::ptr::null::<i8>(),
            );

            let want_callbacks = XIMPreeditCallbacks | XIMStatusCallbacks;
            let want_callbacks_no_status = XIMPreeditCallbacks | XIMStatusNothing;
            let want_over_spot = XIMPreeditPosition | XIMStatusNothing;
            let want_rooted = XIMPreeditNothing | XIMStatusNothing;

            let (chosen_style, style_kind) = if !styles_ptr.is_null() {
                let count = (*styles_ptr).count_styles as usize;
                let supported = std::slice::from_raw_parts((*styles_ptr).supported_styles, count);

                let has = |mask: c_ulong| supported.iter().any(|&s| s == mask);

                let result = if has(want_callbacks) {
                    (want_callbacks, ImeStyle::Callbacks)
                } else if has(want_callbacks_no_status) {
                    (want_callbacks_no_status, ImeStyle::Callbacks)
                } else if has(want_over_spot) {
                    (want_over_spot, ImeStyle::OverTheSpot)
                } else {
                    (want_rooted, ImeStyle::Rooted)
                };

                (xlib.XFree)(styles_ptr as *mut c_void);
                result
            } else {
                // IM did not advertise any styles — fall back to rooted.
                (want_rooted, ImeStyle::Rooted)
            };

            let sink = Box::new(ImePreeditSink::new());

            let xic = match style_kind {
                ImeStyle::Callbacks => {
                    // Build XIMCallback structs pointing at our sink, then
                    // bundle them in a XVaNestedList for XNPreeditAttributes.
                    let sink_ptr = &*sink as *const ImePreeditSink as *mut c_void;
                    let start_cb = XIMCallback {
                        client_data: sink_ptr,
                        callback: Some(preedit_start_cb),
                    };
                    let done_cb = XIMCallback {
                        client_data: sink_ptr,
                        callback: Some(preedit_done_cb),
                    };
                    let draw_cb = XIMCallback {
                        client_data: sink_ptr,
                        callback: Some(preedit_draw_cb),
                    };
                    let caret_cb = XIMCallback {
                        client_data: sink_ptr,
                        callback: Some(preedit_caret_cb),
                    };

                    let preedit_attrs = (xlib.XVaCreateNestedList)(
                        0,
                        XN_PREEDIT_START_CALLBACK.as_ptr() as *const i8,
                        &start_cb as *const XIMCallback,
                        XN_PREEDIT_DONE_CALLBACK.as_ptr() as *const i8,
                        &done_cb as *const XIMCallback,
                        XN_PREEDIT_DRAW_CALLBACK.as_ptr() as *const i8,
                        &draw_cb as *const XIMCallback,
                        XN_PREEDIT_CARET_CALLBACK.as_ptr() as *const i8,
                        &caret_cb as *const XIMCallback,
                        std::ptr::null::<i8>(),
                    );

                    let xic = (xlib.XCreateIC)(
                        xim,
                        XN_INPUT_STYLE.as_ptr() as *const i8,
                        chosen_style,
                        XN_CLIENT_WINDOW.as_ptr() as *const i8,
                        window,
                        XN_FOCUS_WINDOW.as_ptr() as *const i8,
                        window,
                        XN_PREEDIT_ATTRIBUTES.as_ptr() as *const i8,
                        preedit_attrs,
                        std::ptr::null::<i8>(),
                    );

                    // XVaCreateNestedList allocates with Xmalloc — free it.
                    if !preedit_attrs.is_null() {
                        (xlib.XFree)(preedit_attrs);
                    }

                    xic
                }
                ImeStyle::OverTheSpot | ImeStyle::Rooted => (xlib.XCreateIC)(
                    xim,
                    XN_INPUT_STYLE.as_ptr() as *const i8,
                    chosen_style,
                    XN_CLIENT_WINDOW.as_ptr() as *const i8,
                    window,
                    XN_FOCUS_WINDOW.as_ptr() as *const i8,
                    window,
                    std::ptr::null::<i8>(),
                ),
            };

            if xic.is_null() {
                log_warn!(
                    LogCategory::Input,
                    "[X11 IME] XCreateIC failed for style {:?}; IME unavailable.",
                    style_kind
                );
                (xlib.XCloseIM)(xim);
                return None;
            }

            (xlib.XSetICFocus)(xic);

            log_debug!(
                LogCategory::Input,
                "[X11 IME] Initialized with style {:?}",
                style_kind
            );

            Some(Self {
                xlib: xlib.clone(),
                xim,
                xic,
                style: style_kind,
                sink,
            })
        }
    }

    /// Get the XIC (X Input Context) for setting IME properties
    pub(super) fn get_xic(&self) -> XIC {
        self.xic
    }

    /// Focus or unfocus the X11 input context based on whether an editable node is focused,
    /// matching Wayland/macOS so IM candidate windows do not open on non-editable elements.
    pub(super) fn set_ic_focused(&self, focused: bool) {
        unsafe {
            if focused {
                (self.xlib.XSetICFocus)(self.xic);
            } else {
                (self.xlib.XUnsetICFocus)(self.xic);
            }
        }
    }

    /// True when the negotiated style is `OverTheSpot`: callers should push
    /// `XNSpotLocation` updates on caret moves so the IM can position its
    /// candidate window.
    pub(super) fn wants_spot_location_updates(&self) -> bool {
        matches!(self.style, ImeStyle::OverTheSpot)
    }

    /// Drain any pending preedit update produced by the XIM callbacks since
    /// the last call. Returns `Some((text, caret))` if state changed,
    /// otherwise `None`. `text == None` means composition ended.
    pub(super) fn drain_preedit(&self) -> Option<(Option<String>, i32)> {
        if !self.sink.dirty.get() {
            return None;
        }
        self.sink.dirty.set(false);
        let text = self.sink.text.borrow().clone();
        Some((text, self.sink.caret.get()))
    }

    /// Filters an event through the IME.
    /// Returns `true` if the event was consumed by the IME.
    pub(super) fn filter_event(&self, event: &mut XEvent) -> bool {
        unsafe { (self.xlib.XFilterEvent)(event, 0) != 0 }
    }

    /// Translates a key event into a character and a keysym, considering the IME.
    pub(super) fn lookup_string(&self, event: &mut XKeyEvent) -> (Option<String>, Option<KeySym>) {
        // Use `Xutf8LookupString` so committed bytes are UTF-8 even under non-UTF-8 locales.
        let lookup = self.xlib.Xutf8LookupString;
        let xic = self.xic;
        let event: *mut XKeyEvent = event;
        lookup_string_with(|buf, len, keysym, status| unsafe {
            (lookup)(xic, event, buf, len, keysym, status)
        })
    }
}

/// Calls an `X*LookupString`-compatible closure, retrying with a heap buffer if `XBufferOverflow`
/// indicates the 32-byte stack buffer was too small (for example, multi-character CJK commits).
pub(super) fn lookup_string_with<F>(mut lookup: F) -> (Option<String>, Option<KeySym>)
where
    F: FnMut(*mut c_char, i32, *mut KeySym, *mut i32) -> i32,
{
    let mut keysym: KeySym = 0;
    let mut status: i32 = 0;
    let mut stack: [c_char; 32] = [0; 32];

    let mut count = lookup(
        stack.as_mut_ptr(),
        stack.len() as i32,
        &mut keysym as *mut KeySym,
        &mut status as *mut i32,
    );

    let mut heap: Vec<c_char> = Vec::new();
    if status == XBufferOverflow && count > 0 {
        heap = vec![0; count as usize];
        count = lookup(
            heap.as_mut_ptr(),
            heap.len() as i32,
            &mut keysym as *mut KeySym,
            &mut status as *mut i32,
        );
    }

    // XLookupNone / XLookupKeySym leave the buffer untouched (count == 0);
    // a second overflow would mean the IM lied about the size.
    let has_text = count > 0 && !matches!(status, XBufferOverflow | XLookupNone | XLookupKeySym);
    let chars = if has_text {
        // Use count to slice the buffer rather than CStr::from_ptr, which would
        // read past the buffer if X11 fills it with no null terminator.
        let src: &[c_char] = if heap.is_empty() { &stack } else { &heap };
        let end = (count as usize).min(src.len());
        let bytes: Vec<u8> = src[..end].iter().map(|b| *b as u8).collect();
        Some(String::from_utf8_lossy(&bytes).into_owned())
    } else {
        None
    };

    let keysym = if keysym != 0 { Some(keysym) } else { None };

    (chars, keysym)
}

// XIM preedit callbacks invoked synchronously during `XFilterEvent` on the main thread.
// `XIMText.string` uses the multi-byte `*mut c_char` layout (UTF-8 via `XSetLocaleModifiers`);
// unexpected wide-character texts (`encoding_is_wchar != 0`) are treated as empty.

unsafe extern "C" fn preedit_start_cb(
    _xic: XIC,
    client_data: *mut c_void,
    _call_data: *mut c_void,
) {
    if client_data.is_null() {
        return;
    }
    let sink = &*(client_data as *const ImePreeditSink);
    sink.text.borrow_mut().replace(String::new());
    sink.caret.set(0);
    sink.dirty.set(true);
}

unsafe extern "C" fn preedit_done_cb(_xic: XIC, client_data: *mut c_void, _call_data: *mut c_void) {
    if client_data.is_null() {
        return;
    }
    let sink = &*(client_data as *const ImePreeditSink);
    *sink.text.borrow_mut() = None;
    sink.caret.set(0);
    sink.dirty.set(true);
}

unsafe extern "C" fn preedit_draw_cb(_xic: XIC, client_data: *mut c_void, call_data: *mut c_void) {
    if client_data.is_null() || call_data.is_null() {
        return;
    }
    let sink = &*(client_data as *const ImePreeditSink);
    let draw = &*(call_data as *const XIMPreeditDrawCallbackStruct);

    // Read the replacement substring out of XIMText. If `text` is null, the
    // IM is asking us to delete `chg_length` chars at `chg_first` (string
    // shrinking — common when backspacing in preedit).
    let replacement = if draw.text.is_null() {
        String::new()
    } else {
        let text = &*draw.text;
        if text.encoding_is_wchar != 0 || text.string.is_null() {
            String::new()
        } else {
            CStr::from_ptr(text.string).to_string_lossy().into_owned()
        }
    };

    let mut current = sink.text.borrow_mut();
    let mut buf = current.take().unwrap_or_default();

    // The XIM spec says chg_first / chg_length are in characters, not bytes.
    // Work in chars and collect back to a String.
    let mut chars: Vec<char> = buf.chars().collect();
    let chg_first = draw.chg_first.max(0) as usize;
    let chg_length = draw.chg_length.max(0) as usize;
    let end = chg_first.saturating_add(chg_length).min(chars.len());
    let start = chg_first.min(chars.len());
    let new_chars: Vec<char> = replacement.chars().collect();
    chars.splice(start..end, new_chars.iter().cloned());
    buf = chars.into_iter().collect();

    sink.caret.set(draw.caret);
    *current = Some(buf);
    sink.dirty.set(true);
}

unsafe extern "C" fn preedit_caret_cb(_xic: XIC, client_data: *mut c_void, call_data: *mut c_void) {
    if client_data.is_null() || call_data.is_null() {
        return;
    }
    let sink = &*(client_data as *const ImePreeditSink);
    let caret = &*(call_data as *const XIMPreeditCaretCallbackStruct);
    sink.caret.set(caret.position);
    sink.dirty.set(true);
}

impl Drop for ImeManager {
    fn drop(&mut self) {
        unsafe {
            (self.xlib.XDestroyIC)(self.xic);
            (self.xlib.XCloseIM)(self.xim);
        }
    }
}

// Event Handler - Main Implementation

impl X11Window {
    // V2 Cross-Platform Event Processing (from macOS/Windows)

    // Event Handlers (State-Diffing Pattern)

    /// Handle mouse button press/release events
    pub fn handle_mouse_button(&mut self, event: &XButtonEvent) -> ProcessEventResult {
        let is_down = event.type_ == ButtonPress;
        // X11 event coordinates are physical pixels; downstream state uses logical pixels.
        let position = self.to_logical_pos(event.x as f32, event.y as f32);

        // Pointer is grabbed (`owner_events=False`) by open menus; presses outside menu bounds
        // (negative or >= size) dismiss the menu rather than triggering an item.
        if is_down
            && self.common.current_window_state().flags.window_type
                == azul_core::window::WindowType::Menu
        {
            let size = self.common.current_window_state().size.dimensions;
            if position.x < 0.0
                || position.y < 0.0
                || position.x >= size.width
                || position.y >= size.height
            {
                // Transient popups must notify the engine via `post_dismissed` and request a
                // close (which later calls `close()` -> ungrab + `XDestroyWindow`) so the parent
                // manager clears popup state instead of leaking a ghost popup.
                {
                    use crate::desktop::shell2::common::event::PlatformWindow;
                    if crate::desktop::shell2::common::transient::post_dismissed(
                        self.common.current_window_state(),
                    ) {
                        let _ = self.request_window_close("x11.popup.outside_press");
                        self.request_regeneration_all_windows();
                        return ProcessEventResult::DoNothing;
                    }
                }
                // Dismiss the entire menu chain (closing `self` last, idempotently) because the
                // pointer grab belongs to the top-most popup rather than necessarily this window.
                self.dismiss_menu_chain(self.window as u64);
                return ProcessEventResult::DoNothing;
            }
        }

        // Map X11 button to MouseButton
        let button = match event.button {
            1 => MouseButton::Left,
            2 => MouseButton::Middle,
            3 => MouseButton::Right,
            4 if is_down => {
                // Scroll up - handle separately
                return self.handle_scroll(0.0, 1.0, position);
            }
            5 if is_down => {
                // Scroll down - handle separately
                return self.handle_scroll(0.0, -1.0, position);
            }
            6 if is_down => {
                // Horizontal wheel left (X11 button 6); sign follows vertical convention (4=+1, 5=-1).
                return self.handle_scroll(1.0, 0.0, position);
            }
            7 if is_down => {
                // Horizontal wheel right (X11 button 7).
                return self.handle_scroll(-1.0, 0.0, position);
            }
            4..=7 => {
                // Swallow wheel button-release events (X11 sends press+release pairs for buttons 4-7);
                // only press events carry scroll deltas.
                return ProcessEventResult::DoNothing;
            }
            _ => MouseButton::Other(event.button as u8),
        };

        // CSD resize band for frameless non-maximized/non-fullscreen windows via `_NET_WM_MOVERESIZE`
        // (maximized windows skip this so titlebar drags and double-clicks at y=0 are not swallowed).
        if is_down && button == MouseButton::Left {
            use crate::desktop::shell2::common::event::{
                csd_resize_edge_for_press, CsdResizeEdge, CSD_RESIZE_BAND_PX,
            };
            let ws = self.common.current_window_state();
            let size = ws.size.dimensions;
            let (decorations, frame) = (ws.flags.decorations, ws.flags.frame);
            // Match the decoration check used when configuring WM hints so CSD resize edges
            // activate only when the window has no server-side frame.
            let frameless = super::motif_decor_bits(decorations) == 0;
            if let Some(edge) =
                csd_resize_edge_for_press(position, frameless, size, frame, CSD_RESIZE_BAND_PX)
            {
                // `_NET_WM_MOVERESIZE` directions: 0=TopLeft, 1=Top, 2=TopRight,
                // 3=Right, 4=BottomRight, 5=Bottom, 6=BottomLeft, 7=Left.
                let direction: std::os::raw::c_long = match edge {
                    CsdResizeEdge::TopLeft => 0,
                    CsdResizeEdge::Top => 1,
                    CsdResizeEdge::TopRight => 2,
                    CsdResizeEdge::Right => 3,
                    CsdResizeEdge::BottomRight => 4,
                    CsdResizeEdge::Bottom => 5,
                    CsdResizeEdge::BottomLeft => 6,
                    CsdResizeEdge::Left => 7,
                };
                self.begin_net_wm_moveresize(
                    event.x_root as std::os::raw::c_long,
                    event.y_root as std::os::raw::c_long,
                    direction,
                );
                return ProcessEventResult::DoNothing;
            }
        }

        // Route scrollbar press before state updates; `scrollbar_stops_the_button_event` decides
        // whether scrollbar interaction suppresses normal button event dispatch.
        let mut ended_scrollbar_drag = false;
        if is_down {
            if let Some(handled) = PlatformWindow::route_pointer_press(
                self,
                position,
                button,
                "x11.handle_mouse_button.scrollbar_click",
            ) {
                if scrollbar_stops_the_button_event(is_down, true) {
                    return handled;
                }
            }
        } else if PlatformWindow::end_scrollbar_drag(
            self,
            position,
            button,
            "x11.handle_mouse_button.scrollbar_release",
        )
        .is_some()
        {
            ended_scrollbar_drag = true;
            if scrollbar_stops_the_button_event(is_down, true) {
                return ProcessEventResult::ShouldReRenderCurrentWindow;
            }
        }

        // Save previous state before making changes
        self.snapshot_window_state_baseline("x11.handle_mouse_button");

        // Update modifier state from X11 event state field
        self.update_modifiers_from_x11_state(event.state);

        // Update mouse state
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);

        // Set appropriate button flag
        match button {
            MouseButton::Left => self.common.mouse_state_mut().left_down = is_down,
            MouseButton::Right => self.common.mouse_state_mut().right_down = is_down,
            MouseButton::Middle => self.common.mouse_state_mut().middle_down = is_down,
            _ => {}
        }

        // Record input sample for gesture detection
        // X11 provides x_root/y_root as native screen-absolute coordinates
        let button_state = match button {
            MouseButton::Left => BUTTON_STATE_LEFT,
            MouseButton::Right => BUTTON_STATE_RIGHT,
            MouseButton::Middle => BUTTON_STATE_MIDDLE,
            _ => BUTTON_STATE_NONE,
        };
        let screen_pos = self.to_logical_pos(event.x_root as f32, event.y_root as f32);
        self.record_input_sample(position, button_state, is_down, !is_down, Some(screen_pos));

        // Update hit test
        self.update_hit_test(position);

        // A composited `<webview>` page under the pointer gets the press
        // too (the window's own events for its node still run).
        let _ = PlatformWindow::route_webview_pointer(
            self,
            position,
            WebViewPointer::Button {
                button,
                pressed: is_down,
            },
        );

        // Show context menu on right-button release, continuing through event dispatch so
        // `RightMouseUp` transitions are not lost in the state delta.
        if !is_down && button == MouseButton::Right {
            self.try_show_context_menu(position);
        }

        // X11 middle-click paste: insert `PRIMARY` selection at the caret placed by button-2 press,
        // only when an editable node is active to avoid blocking on the selection owner unnecessarily.
        if !is_down
            && button == MouseButton::Middle
            && self
                .common
                .layout_window
                .as_ref()
                .is_some_and(|lw| lw.text_edit_manager.has_active_editing())
        {
            if let Some(text) = super::clipboard::get_primary_content() {
                if !text.is_empty() {
                    if let Some(ref mut layout_window) = self.common.layout_window {
                        layout_window.record_text_input(&text);
                    }
                }
            }
        }

        // V2 system will automatically detect MouseDown/MouseUp and dispatch callbacks
        let result = self.process_window_events(0);

        // Claim X11 `PRIMARY` selection after the event pass finalizes text selection.
        if !is_down && button == MouseButton::Left {
            self.publish_primary_selection();
        }

        if ended_scrollbar_drag {
            // Propagate re-render requirement after scrollbar drag ends.
            return result.max(ProcessEventResult::ShouldReRenderCurrentWindow);
        }

        result
    }

    /// Claim the X11 `PRIMARY` selection with the currently selected text.
    fn publish_primary_selection(&mut self) {
        let text = {
            let Some(lw) = self.common.layout_window.as_ref() else {
                return;
            };
            if !lw.text_edit_manager.has_active_editing() {
                return;
            }
            let dom_id = lw
                .text_edit_manager
                .get_editing_dom_id()
                .unwrap_or(DomId { inner: 0 });
            match lw.get_selected_content_for_clipboard(&dom_id) {
                Some(content) => content.plain_text.as_str().to_string(),
                None => return,
            }
        };
        if text.is_empty() {
            return;
        }
        if let Err(e) = super::clipboard::write_to_primary(&text) {
            log_warn!(
                LogCategory::Resources,
                "[X11] failed to claim the PRIMARY selection: {e}"
            );
        }
    }

    /// Handle mouse motion events
    pub fn handle_mouse_move(&mut self, event: &XMotionEvent) -> ProcessEventResult {
        // Physical (X11 wire) → logical.
        let position = self.to_logical_pos(event.x as f32, event.y as f32);

        // A held scrollbar thumb takes the move (not part of the normal event
        // system); the shared helper records the cursor and swallows the delta.
        if let Some(result) = PlatformWindow::route_pointer_move(
            self,
            position,
            "x11.handle_mouse_move.scrollbar_drag",
        ) {
            return result;
        }

        // Save previous state before making changes
        self.snapshot_window_state_baseline("x11.handle_mouse_move");

        // Update modifier state from X11 event state field
        self.update_modifiers_from_x11_state(event.state);

        // Update mouse state
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);

        // Record input sample for gesture detection (movement during button press)
        // X11 provides x_root/y_root as native screen-absolute coordinates
        let ms = &self.common.current_window_state().mouse_state;
        let button_state =
            (ms.left_down as u8) | ((ms.right_down as u8) << 1) | ((ms.middle_down as u8) << 2);
        let screen_pos = self.to_logical_pos(event.x_root as f32, event.y_root as f32);
        self.record_input_sample(position, button_state, false, false, Some(screen_pos));

        // Update hit test
        self.update_hit_test(position);

        // A composited `<webview>` page under the pointer (or holding it
        // since a press) follows it.
        let _ = PlatformWindow::route_webview_pointer(self, position, WebViewPointer::Move);

        // Update cursor from CSS properties before callbacks so callbacks can override it.
        if let Some(layout_window) = self.common.layout_window.as_ref() {
            if let Some(hit_test) = layout_window
                .hover_manager
                .get_current(&InputPointId::Mouse)
            {
                let cursor_test = layout_window.compute_cursor_type_hit_test(hit_test);
                // Update the window state cursor type
                self.common.mouse_state_mut().mouse_cursor_type =
                    Some(cursor_test.cursor_icon).into();
                // Set the actual OS cursor
                self.set_cursor(cursor_test.cursor_icon);
            }
        }

        // V2 system will detect MouseOver/MouseEnter/MouseLeave/Drag from state diff
        self.process_window_events(0)
    }

    /// Handle mouse entering/leaving window
    pub fn handle_mouse_crossing(&mut self, event: &XCrossingEvent) -> ProcessEventResult {
        // Ignore grab/ungrab crossing events synthesized when opening/closing menus so pointer
        // grabs do not clear parent hover state or re-trigger enter passes.
        if event.mode == NotifyGrab || event.mode == NotifyUngrab {
            return ProcessEventResult::DoNothing;
        }

        // Physical (X11 wire) → logical.
        let position = self.to_logical_pos(event.x as f32, event.y as f32);

        // Save previous state before making changes
        self.snapshot_window_state_baseline("x11.handle_mouse_crossing");

        // Update modifier state from X11 event state field
        self.update_modifiers_from_x11_state(event.state);

        // Update mouse state based on enter/leave
        if event.type_ == EnterNotify {
            self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);
            self.update_hit_test(position);
        } else if event.type_ == LeaveNotify {
            self.common.mouse_state_mut().cursor_position = CursorPosition::OutOfWindow(position);
            // Clear hit test on pointer exit unless a drag is active (latched by `push_hit_test_latched`).
            self.push_hit_test_latched(FullHitTest::empty(None));
        }

        // V2 system will detect MouseEnter/MouseLeave from state diff
        self.process_window_events(0)
    }

    /// Handle a discrete wheel detent (buttons 4-7) using X11 sign convention (up = +1, left = +1).
    fn handle_scroll(
        &mut self,
        delta_x: f32,
        delta_y: f32,
        position: LogicalPosition,
    ) -> ProcessEventResult {
        self.handle_scroll_input(
            delta_x * X11_SCROLL_TICK_PIXELS,
            delta_y * X11_SCROLL_TICK_PIXELS,
            position,
            false,
        )
    }

    /// Handle scroll input in pixels (X11 sign convention). `continuous` distinguishes smooth
    /// touchpad/trackpoint deltas from discrete wheel ticks so they do not stack velocity impulses.
    pub(super) fn handle_scroll_input(
        &mut self,
        delta_x: f32,
        delta_y: f32,
        position: LogicalPosition,
        continuous: bool,
    ) -> ProcessEventResult {
        self.handle_scroll_input_for_seat(
            azul_core::window::PRIMARY_POINTER_SEAT,
            delta_x,
            delta_y,
            position,
            continuous,
        )
    }

    /// [`Self::handle_scroll_input`] for a specific pointer seat, updating that seat's hover
    /// history while sharing the window's scroll-physics timer and input queue.
    pub(super) fn handle_scroll_input_for_seat(
        &mut self,
        seat_id: u64,
        delta_x: f32,
        delta_y: f32,
        position: LogicalPosition,
        continuous: bool,
    ) -> ProcessEventResult {
        // Save previous state before making changes
        self.snapshot_window_state_baseline("x11.handle_scroll_input");

        // Track latest continuous scroll timestamp for synthetic `TrackpadEnd` timeout detection
        // (XI2 emits no gesture-end event; discrete wheels must not arm this).
        if continuous {
            self.last_continuous_scroll = Some(std::time::Instant::now());
        }

        // Update hit test
        if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
            self.update_hit_test(position);
            // A composited `<webview>` page under the pointer scrolls itself
            // (its delta: positive y scrolls the content up; X11's is the
            // other way round).
            let _ = PlatformWindow::route_webview_pointer(
                self,
                position,
                WebViewPointer::Wheel {
                    delta: LogicalPosition::new(-delta_x, -delta_y),
                },
            );
        } else {
            use crate::desktop::shell2::common::event::PlatformWindow;
            self.update_seat_hit_test_at(seat_id, position);
        }

        // Queue scroll input for the physics timer instead of directly setting offsets.
        {
            let mut should_start_timer = false;
            let mut input_queue_clone = None;

            if let Some(ref mut layout_window) = self.common.layout_window {
                use azul_core::task::Instant;
                use azul_layout::managers::scroll_state::ScrollInputSource;

                let now = Instant::from(std::time::Instant::now());

                let (source, device) = if continuous {
                    (
                        ScrollInputSource::TrackpadContinuous,
                        azul_layout::managers::scroll_state::ScrollInputDevice::Touchpad,
                    )
                } else {
                    (
                        ScrollInputSource::WheelDiscrete,
                        azul_layout::managers::scroll_state::ScrollInputDevice::MouseWheel,
                    )
                };

                azul_layout::scroll_timer::trace_scroll_input(
                    layout_window.settings.window.scroll_debug,
                    "x11",
                    delta_x,
                    delta_y,
                    continuous,
                    if continuous {
                        "TrackpadContinuous"
                    } else {
                        "WheelDiscrete"
                    },
                    if continuous { "Touchpad" } else { "MouseWheel" },
                );

                if let Some((_dom_id, _node_id, start_timer)) =
                    layout_window.scroll_manager.record_scroll_from_hit_test(
                        // Raw delta; direction sign is applied centrally in
                        // ScrollManager::record_scroll_input (natural-scroll flag).
                        delta_x,
                        delta_y,
                        source,
                        device,
                        &layout_window.hover_manager,
                        &InputPointId::for_seat(seat_id),
                        now,
                    )
                {
                    // Only start the scroll physics timer if it is not already registered;
                    // overwriting an active timer would reset velocity and tick phase mid-gesture.
                    should_start_timer = start_timer
                        && !layout_window
                            .timers
                            .contains_key(&azul_core::task::SCROLL_MOMENTUM_TIMER_ID);
                    if start_timer {
                        input_queue_clone = Some(layout_window.scroll_manager.get_input_queue());
                    }
                }
            }

            // Start the scroll momentum timer if this is the first input
            if should_start_timer {
                if let Some(queue) = input_queue_clone {
                    let timer = azul_layout::scroll_timer::create_scroll_physics_timer(
                        queue,
                        self.resources.system_style.scroll_physics.clone(),
                        self.common.frame_interval_nanos(),
                    );
                    self.start_timer(azul_core::task::SCROLL_MOMENTUM_TIMER_ID.id, timer);
                }
            }
        }

        // V2 system will detect Scroll event from recorded state
        self.process_window_events(0)
    }

    /// Handle keyboard events (key press/release)
    pub fn handle_keyboard(&mut self, event: &mut XKeyEvent) -> ProcessEventResult {
        let is_down = event.type_ == KeyPress;

        // A composited `<webview>` page with the keyboard focus takes the
        // key as a keysym (no input method inside the page yet), and the
        // window's own key handling does not see it.
        let webview_focused = self.common.layout_window.as_ref().is_some_and(|lw| {
            lw.webviews.is_composited()
                && lw
                    .focus_manager
                    .get_focused_node()
                    .is_some_and(|node| lw.webviews.view_at(*node).is_some())
        });
        if webview_focused {
            let mut keysym: KeySym = 0;
            let mut buffer = [0; 8];
            unsafe {
                (self.xlib.XLookupString)(
                    event,
                    buffer.as_mut_ptr(),
                    buffer.len() as i32,
                    &mut keysym,
                    std::ptr::null_mut(),
                );
            }
            self.update_modifiers_from_x11_state(event.state);
            #[allow(clippy::cast_possible_truncation)]
            let keysym = keysym as u32;
            if PlatformWindow::route_webview_key(self, keysym, event.keycode, is_down) {
                return ProcessEventResult::DoNothing;
            }
        }

        // Translate `KeyPress` via IME (`Xutf8LookupString` is undefined for `KeyRelease`, which
        // falls back to `XLookupString` below), then drain preedit callbacks into `text_edit_manager`.
        let (char_str, keysym) = if let (true, Some(ime)) = (is_down, self.ime_manager.as_ref()) {
            let result = ime.lookup_string(event);
            if let Some((preedit, caret)) = ime.drain_preedit() {
                if let Some(ref mut lw) = self.common.layout_window {
                    match preedit {
                        Some(t) if !t.is_empty() => {
                            lw.text_edit_manager.set_preedit(t, caret, caret);
                        }
                        _ => {
                            // X11 reports committed IME text directly from `Xutf8LookupString` when
                            // preedit ends; commit only if preedit was active, otherwise cancel.
                            let committed = result
                                .0
                                .as_deref()
                                .filter(|t| !t.is_empty())
                                .map(std::string::ToString::to_string);
                            match committed {
                                // `Xutf8LookupString` also returns text for ordinary keystrokes while
                                // an IME is attached; `preedit_text.is_some()` gates `commit_composition`
                                // to active compositions so ordinary typing does not emit `CompositionEnd`.
                                Some(text) if lw.text_edit_manager.preedit_text.is_some() => {
                                    // `commit_composition` clears the preedit
                                    // itself, so there is no second call here.
                                    lw.text_edit_manager.commit_composition(text);
                                }
                                _ => lw.text_edit_manager.clear_preedit(),
                            }
                        }
                    }
                    // Splice composition glyphs into the text cache for inline preedit rendering.
                    if let Some((dom_id, node_id)) = lw
                        .text_edit_manager
                        .get_editing_dom_id()
                        .zip(lw.text_edit_manager.get_editing_node_id())
                    {
                        lw.apply_preedit_to_text_cache(dom_id, node_id);
                    }
                }
            }
            result
        } else {
            // No IME available, or a KeyRelease (see above): core lookup.
            let mut keysym: KeySym = 0;
            let mut buffer = [0; 32];
            let count = unsafe {
                (self.xlib.XLookupString)(
                    event,
                    buffer.as_mut_ptr(),
                    buffer.len() as i32,
                    &mut keysym,
                    std::ptr::null_mut(),
                )
            };
            // `XLookupString` uses the locale encoding (non-UTF-8 locales can produce invalid UTF-8);
            // fall back to `keysym_to_text` off-Linux (e.g. XQuartz) or when libxkbcommon is absent.
            let keysym_fallback = cfg!(not(target_os = "linux")) || self.xkb.is_none();
            let chars = if count > 0 {
                // Use count to slice the buffer rather than CStr::from_ptr, which would
                // read past the buffer if all 32 bytes are filled with no null terminator.
                let bytes: Vec<u8> = buffer[..count as usize].iter().map(|b| *b as u8).collect();
                match String::from_utf8(bytes) {
                    Ok(text) => text,
                    Err(e) if keysym_fallback => keysym_to_text(keysym)
                        .unwrap_or_else(|| String::from_utf8_lossy(e.as_bytes()).into_owned()),
                    Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
                }
            } else if keysym_fallback {
                keysym_to_text(keysym).unwrap_or_default()
            } else {
                String::new()
            };
            (Some(chars), Some(keysym))
        };

        // Apply dead-key/Compose sequences on the no-XIM path (`Xutf8LookupString` already handles
        // composition when XIM is active). Returning `None` suppresses stray accent characters.
        let char_str = match (is_down, self.compose.as_mut(), keysym) {
            (true, Some(sequencer), Some(sym)) => match sequencer.feed(sym as u32) {
                ComposeAction::Commit(text) => Some(text),
                ComposeAction::Composing | ComposeAction::Cancelled => None,
                ComposeAction::Pass => char_str,
            },
            _ => char_str,
        };

        // Escape dismisses an open menu/popup (close() ungrabs the pointer; the
        // run loop drops the window on !is_open).
        if is_down
            && keysym == Some(XK_Escape as KeySym)
            && self.common.current_window_state().flags.window_type
                == azul_core::window::WindowType::Menu
        {
            // close() ungrabs + XDestroyWindow's the popup; setting is_open=false
            // directly would leak the X window (see the click-outside path).
            // Escape dismisses the whole menu chain.
            self.dismiss_menu_chain(self.window as u64);
            return ProcessEventResult::DoNothing;
        }

        // Resolve the VirtualKeyCode from the physical key (group 0 / level 0)
        // rather than the composed keysym: `1` pressed, Shift pressed, `1`
        // released reports XK_exclam, which would leave the base key stuck in
        // `pressed_virtual_keycodes`. Falls back to the looked-up keysym when
        // XKB is unavailable.
        let vk_pressed = self
            .unmodified_keysym(event.keycode)
            .and_then(keysym_to_virtual_keycode)
            .or_else(|| keysym.and_then(keysym_to_virtual_keycode));

        // Save previous state before making changes.
        // Detect key repeat: if the key is already in pressed_virtual_keycodes,
        // clear current_virtual_keycode in the snapshot so state diffing sees
        // None -> Some(key).
        let is_repeat = is_down
            && vk_pressed
                .map(|vk| {
                    self.common
                        .current_window_state()
                        .keyboard_state
                        .pressed_virtual_keycodes
                        .as_ref()
                        .iter()
                        .any(|k| *k == vk)
                })
                .unwrap_or(false);

        let mut prev_snapshot = self.common.current_window_state().clone();
        if is_repeat {
            prev_snapshot.keyboard_state.current_virtual_keycode =
                azul_core::window::OptionVirtualKeyCode::None;
        }
        self.set_previous_window_state(prev_snapshot);

        // Sync modifier mask from the X11 event `state` before applying this key's own press/release,
        // since `event.state` reflects modifier state prior to the current key event.
        self.update_modifiers_from_x11_state(event.state);

        // Record printable text input on key press, filtering out ASCII control characters (such as
        // Backspace/Tab/Enter/Escape/Delete) that `VirtualKeyCode` handles separately.
        if is_down {
            if let Some(ref text) = char_str {
                let is_control_only = text.chars().all(|c| c.is_control());
                if !text.is_empty() && !is_control_only {
                    if let Some(ref mut layout_window) = self.common.layout_window {
                        layout_window.record_text_input(text);
                    }
                }
            }
        }

        // Update keyboard state with virtual key and scancode
        apply_key_state_change(
            self.common.keyboard_state_mut(),
            &mut self.pressed_key_vks,
            event.keycode as u32,
            vk_pressed,
            is_down,
        );

        // Character input is now handled by V2 event system
        // current_char field has been removed from KeyboardState

        // V2 system will detect VirtualKeyDown/VirtualKeyUp/TextInput from state diff
        self.process_window_events(0)
    }

    // Helper Functions for V2 Event System

    /// Sync modifier flags in `KeyboardState` from an X11 event's `state` bitmask using
    /// `self.modifier_masks` (queried via `XGetModifierMapping` and refreshed on `MappingNotify`).
    pub(super) fn update_modifiers_from_x11_state(&mut self, state: std::ffi::c_uint) {
        let masks = self.modifier_masks;
        apply_modifier_mask_state(self.common.keyboard_state_mut(), masks, state);
    }

    /// Clear all pressed keys and scancodes (called on focus loss so keys released while another
    /// window held focus do not remain stuck; `resync_keyboard_state_from_vector` restores on focus).
    pub(super) fn clear_keyboard_state(&mut self) {
        use azul_core::window::{OptionVirtualKeyCode, ScanCodeVec, VirtualKeyCodeVec};

        let keyboard_state = self.common.keyboard_state_mut();
        keyboard_state.pressed_virtual_keycodes = VirtualKeyCodeVec::from_vec(Vec::new());
        keyboard_state.pressed_scancodes = ScanCodeVec::from_vec(Vec::new());
        keyboard_state.current_virtual_keycode = OptionVirtualKeyCode::None;
        keyboard_state.sync_modifiers();
        // The press→code record mirrors the lists above and has to die with
        // them: an entry that outlived its list would make a much later release
        // of the same physical key remove a code nobody pressed.
        self.pressed_key_vks.clear();
    }

    /// Look up the unmodified (group 0, level 0) keysym for `keycode` via XKB, or `None` if XKB
    /// is unavailable or the keycode is unbound.
    pub(super) fn unmodified_keysym(&self, keycode: u32) -> Option<KeySym> {
        let to_keysym = self.xlib.XkbKeycodeToKeysym?;
        // X11 keycodes are 8-bit; the c_uint field is protocol padding.
        let keysym = unsafe { (to_keysym)(self.display, keycode as KeyCode, 0, 0) };
        if keysym == NoSymbol {
            None
        } else {
            Some(keysym)
        }
    }

    /// Rebuild `pressed_virtual_keycodes` and `pressed_scancodes` from a 32-byte X11 key-state
    /// bit vector (`KeymapNotify.key_vector` or `XQueryKeymap`) after focus gain.
    pub(super) fn resync_keyboard_state_from_vector(&mut self, key_vector: &[c_char; 32]) {
        let held = self
            .common
            .current_window_state()
            .keyboard_state
            .current_virtual_keycode
            .into_option();
        self.clear_keyboard_state();

        let Some(to_keysym) = self.xlib.XkbKeycodeToKeysym else {
            // No translation available: leaving the state cleared is still
            // strictly better than leaving it stale.
            return;
        };

        // Keycodes 8..=255 (0..8 are unused by the X protocol).
        for keycode in 8u32..256 {
            let byte = key_vector[(keycode >> 3) as usize] as u8;
            if byte & (1 << (keycode & 7)) == 0 {
                continue;
            }
            self.common
                .keyboard_state_mut()
                .pressed_scancodes
                .insert_hm_item(keycode);
            // Group 0 / level 0: the unshifted keysym, which is what
            // keysym_to_virtual_keycode folds shifted variants back onto.
            let keysym = unsafe { (to_keysym)(self.display, keycode as KeyCode, 0, 0) };
            if let Some(vk) = keysym_to_virtual_keycode(keysym) {
                self.common
                    .keyboard_state_mut()
                    .pressed_virtual_keycodes
                    .insert_hm_item(vk);
                // Record what was seeded, so the release the server has not sent
                // yet removes exactly this code.
                self.pressed_key_vks.insert(keycode, vk);
            }
        }

        // Preserve `current_virtual_keycode` if that key remains pressed; `KeymapNotify` also
        // follows `EnterNotify`, so clearing unconditionally would synthesize a spurious `KeyUp`.
        if let Some(vk) = held {
            if self
                .common
                .current_window_state()
                .keyboard_state
                .is_key_down(vk)
            {
                self.common.keyboard_state_mut().current_virtual_keycode = Some(vk).into();
            }
        }
    }

    /// Update hit test at given position and store in current_window_state
    fn update_hit_test(&mut self, position: LogicalPosition) {
        // Uses WebRender hit-testing in GPU mode or `cpu_hit_tester` in CPU mode (empty if neither is ready).
        let hit_test = self.common.perform_hit_test(position);
        self.push_hit_test_latched(hit_test);
    }

    /// Push `hit_test` into the hover manager, latching non-empty drag targets while a button is held.
    ///
    /// Under X11's implicit passive grab, dragging past the window edge emits `LeaveNotify` and
    /// out-of-bounds hit tests return empty; keeping the active target preserves `Drag`/`Drop`
    /// routing while still allowing moves inside the window to re-target and unpressed exits to clear.
    fn push_hit_test_latched(&mut self, hit_test: FullHitTest) {
        let ms = &self.common.current_window_state().mouse_state;
        let any_button_down = ms.left_down || ms.right_down || ms.middle_down;
        let Some(ref mut layout_window) = self.common.layout_window else {
            return;
        };
        let standing = layout_window
            .hover_manager
            .get_current(&InputPointId::Mouse);
        if let Some(next) = latched_hit_test(any_button_down, standing, hit_test) {
            layout_window
                .hover_manager
                .push_hit_test(InputPointId::Mouse, next);
        }
    }

    /// Handle an XDND drag entering or moving over the window (`EventType::FileHover`), using a
    /// placeholder path list because XDND withholds paths until drop.
    pub fn handle_file_drag_entered(
        &mut self,
        position: LogicalPosition,
        paths: Vec<String>,
    ) -> ProcessEventResult {
        self.snapshot_window_state_baseline("x11.handle_file_drag_entered");
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);
        if !paths.is_empty() {
            if let Some(layout_window) = self.common.layout_window.as_mut() {
                // Forward all hovered file paths rather than truncating multi-file drags.
                layout_window
                    .file_drop_manager
                    .set_hovered_files(paths.iter().map(|p| p.clone().into()).collect());
            }
        }
        self.update_hit_test(position);
        self.process_window_events(0)
    }

    /// XDND drag leaving the window without a drop (emits
    /// `EventType::FileHoverCancel`). Mirrors the macOS `handle_file_drag_exited`.
    pub fn handle_file_drag_exited(&mut self) -> ProcessEventResult {
        self.snapshot_window_state_baseline("x11.handle_file_drag_exited");
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.set_hovered_file(None);
        }
        let result = self.process_window_events(0);
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.clear_hover_cancelled();
        }
        result
    }

    /// XDND drop completed: the real file paths (parsed from `text/uri-list`)
    /// dropped at window-local `position` (emits `EventType::FileDrop`). Mirrors
    /// the macOS `handle_file_drop`.
    pub fn handle_file_drop(
        &mut self,
        position: LogicalPosition,
        paths: Vec<String>,
    ) -> ProcessEventResult {
        self.snapshot_window_state_baseline("x11.handle_file_drop");
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);
        if !paths.is_empty() {
            if let Some(layout_window) = self.common.layout_window.as_mut() {
                // Forward all dropped file paths rather than truncating multi-file drops.
                layout_window
                    .file_drop_manager
                    .set_dropped_files(paths.iter().map(|p| p.clone().into()).collect());
            }
        }
        self.update_hit_test(position);
        let result = self.process_window_events(0);
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.set_dropped_file(None);
        }
        result
    }

    // Scrollbar methods provided by PlatformWindow trait (see common/event.rs)

    // Context Menu Support

    /// Show the context menu for the front-most node under `position` (walking up through
    /// `VirtualView` hosts via `LayoutWindow::context_menu_under_pointer`). Returns `true` if shown.
    fn try_show_context_menu(&mut self, position: LogicalPosition) -> bool {
        // A window with one surface shows its context menu inside itself: the engine opens it
        // from the long press / the secondary press the common event pass sees.
        if crate::desktop::shell2::common::event::PlatformWindow::has_one_surface(&*self) {
            return false;
        }
        let Some((owner, context_menu)) = self
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.context_menu_under_pointer())
        else {
            return false;
        };

        log_debug!(
            LogCategory::Input,
            "[X11 Context Menu] Showing context menu at ({}, {}) for node {:?} with {} items",
            position.x,
            position.y,
            owner,
            context_menu.items.as_slice().len()
        );

        // Queue the window creation instead of creating immediately
        self.show_window_based_context_menu(&context_menu, position);
        true
    }

    /// Queue a window-based context menu for creation in the event loop
    /// This is part of the unified multi-window menu system (Shell2 V2)
    fn show_window_based_context_menu(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: LogicalPosition,
    ) {
        // `position` is this window's logical px; the menu is placed in them
        // and reaches the root window through the window's mapping.
        let mut menu_options = crate::desktop::menu::show_menu(
            menu.clone(),
            self.resources.system_style.clone(),
            Some(self.screen_mapping()),
            None,           // No trigger rect for context menus
            Some(position), // Cursor position
            None,                  // No parent menu
            // Route picked menu items back to this window (`run_menu_picks`).
            self.common.menu_picks.clone(),
        );
        // Parent menu to this window so it shares our X display connection and relative positioning.
        menu_options.parent_window_id = self.window as u64;

        log_debug!(
            LogCategory::Window,
            "[X11] Queuing window-based context menu at screen ({}, {})",
            position.x,
            position.y
        );
        self.pending_window_creates.push(menu_options);
    }
}

// Pressed-key bookkeeping

/// Fold an X11 event's `state` modifier bitmask into `keyboard_state` using `masks` (queried via
/// `XGetModifierMapping` and refreshed on `MappingNotify`).
///
/// Only synthesizes the left-side modifier key when neither left nor right is already recorded,
/// avoiding a phantom left modifier when the user is holding the right-side key.
pub(super) fn apply_modifier_mask_state(
    keyboard_state: &mut azul_core::window::KeyboardState,
    masks: super::ModifierMasks,
    state: std::ffi::c_uint,
) {
    let alt_down = masks.alt != 0 && (state & masks.alt) != 0;
    {
        let mut sync = |down: bool, left: VirtualKeyCode, right: VirtualKeyCode| {
            let already = keyboard_state.is_key_down(left) || keyboard_state.is_key_down(right);
            if down {
                if !already {
                    keyboard_state.pressed_virtual_keycodes.insert_hm_item(left);
                }
            } else {
                keyboard_state
                    .pressed_virtual_keycodes
                    .remove_hm_item(&left);
                keyboard_state
                    .pressed_virtual_keycodes
                    .remove_hm_item(&right);
            }
        };

        sync(
            (state & SHIFT_MASK) != 0,
            VirtualKeyCode::LShift,
            VirtualKeyCode::RShift,
        );
        sync(
            (state & CONTROL_MASK) != 0,
            VirtualKeyCode::LControl,
            VirtualKeyCode::RControl,
        );
        sync(alt_down, VirtualKeyCode::LAlt, VirtualKeyCode::RAlt);
        sync(
            masks.super_key != 0 && (state & masks.super_key) != 0,
            VirtualKeyCode::LWin,
            VirtualKeyCode::RWin,
        );
    }

    // Map AltGr (`ISO_Level3_Shift`, typically `Mod5`) onto `RAlt` without clobbering plain `Alt`.
    if masks.altgr != 0 && (state & masks.altgr) != 0 {
        if !keyboard_state.is_key_down(VirtualKeyCode::RAlt) {
            keyboard_state
                .pressed_virtual_keycodes
                .insert_hm_item(VirtualKeyCode::RAlt);
        }
    } else if !alt_down {
        keyboard_state
            .pressed_virtual_keycodes
            .remove_hm_item(&VirtualKeyCode::RAlt);
    }
    // This function exists to rebuild the pressed set from the X11 modifier
    // mask, so it is exactly a place `modifiers` must be refreshed.
    keyboard_state.sync_modifiers();

    // Sync lock toggles from X11 `state` (`LockMask` = Caps, `Mod2` = Num); Scroll Lock has no
    // fixed X11 modifier mask across keymaps, so leave it unset rather than guessing.
    keyboard_state.locks.caps_lock = (state & LOCK_MASK) != 0;
    keyboard_state.locks.num_lock = (state & MOD2_MASK) != 0;
}

/// Returns `true` when `hit_test` has no hovered nodes in any DOM (stricter than `FullHitTest::is_empty`).
fn hit_test_names_nothing(hit_test: &FullHitTest) -> bool {
    hit_test.hovered_nodes.values().all(HitTest::is_empty)
}

/// Returns `None` to retain `standing` during an active drag when `incoming` is empty; otherwise
/// returns `Some(incoming)`. See [`X11Window::push_hit_test_latched`].
pub(super) fn latched_hit_test(
    any_button_down: bool,
    standing: Option<&FullHitTest>,
    incoming: FullHitTest,
) -> Option<FullHitTest> {
    if !any_button_down || !hit_test_names_nothing(&incoming) {
        return Some(incoming);
    }
    // Hold the standing target only if it actually hit a node; empty predecessors pass through.
    match standing {
        Some(standing) if !hit_test_names_nothing(standing) => None,
        _ => Some(incoming),
    }
}

pub(super) fn apply_key_state_change(
    keyboard_state: &mut azul_core::window::KeyboardState,
    pressed_key_vks: &mut std::collections::BTreeMap<u32, VirtualKeyCode>,
    keycode: u32,
    vk: Option<VirtualKeyCode>,
    is_down: bool,
) {
    if is_down {
        // Detect auto-repeat when `XkbSetDetectableAutoRepeat` is active (repeated `KeyPress`
        // without intervening `KeyRelease`); falls back to `false` on servers without it.
        keyboard_state.is_repeat = pressed_key_vks.contains_key(&keycode);
        if let Some(vk) = vk {
            keyboard_state.pressed_virtual_keycodes.insert_hm_item(vk);
            keyboard_state.current_virtual_keycode = Some(vk).into();

            // Track scancode (X11 keycode is the scancode)
            keyboard_state.pressed_scancodes.insert_hm_item(keycode);
            pressed_key_vks.insert(keycode, vk);
        }
    } else if let Some(vk) = pressed_key_vks.remove(&keycode).or(vk) {
        // A release is never a repeat.
        keyboard_state.is_repeat = false;
        keyboard_state.pressed_virtual_keycodes.remove_hm_item(&vk);
        keyboard_state.current_virtual_keycode = None.into();

        // Remove scancode
        keyboard_state.pressed_scancodes.remove_hm_item(&keycode);
    }
    // Physical key position is layout-independent (`evdev + 8` on X11).
    keyboard_state.current_physical_key = if is_down {
        azul_core::window::OptionPhysicalKey::Some(
            azul_core::window::PhysicalKey::from_x11_keycode(keycode),
        )
    } else {
        azul_core::window::OptionPhysicalKey::None
    };
    keyboard_state.sync_modifiers();
}

// Keycode Conversion

/// Derive text for self-describing X11 keysyms (ASCII, Latin-1, `0x0100_0000 | U` Unicode, and
/// keypad printables) when `XLookupString` fails under a non-UTF-8 locale without libxkbcommon.
pub(super) fn keysym_to_text(keysym: KeySym) -> Option<String> {
    let keysym = u32::try_from(keysym).ok()?;
    let code_point = match keysym {
        0x0020..=0x007E | 0x00A0..=0x00FF => keysym,
        0x0100_0100..=0x0110_FFFF => keysym - 0x0100_0000,
        0xFF80 => u32::from(b' '),                              // KP_Space
        0xFFAA => u32::from(b'*'),                              // KP_Multiply
        0xFFAB => u32::from(b'+'),                              // KP_Add
        0xFFAC => u32::from(b','),                              // KP_Separator
        0xFFAD => u32::from(b'-'),                              // KP_Subtract
        0xFFAE => u32::from(b'.'),                              // KP_Decimal
        0xFFAF => u32::from(b'/'),                              // KP_Divide
        0xFFB0..=0xFFB9 => u32::from(b'0') + (keysym - 0xFFB0), // KP_0 ..= KP_9
        0xFFBD => u32::from(b'='),                              // KP_Equal
        _ => return None,
    };
    char::from_u32(code_point).map(String::from)
}

pub fn keysym_to_virtual_keycode(keysym: KeySym) -> Option<VirtualKeyCode> {
    // This is a partial mapping based on X11/keysymdef.h
    match keysym as u32 {
        XK_BackSpace => Some(VirtualKeyCode::Back),
        XK_Tab => Some(VirtualKeyCode::Tab),
        XK_Return => Some(VirtualKeyCode::Return),
        XK_Pause => Some(VirtualKeyCode::Pause),
        XK_Scroll_Lock => Some(VirtualKeyCode::Scroll),
        XK_Escape => Some(VirtualKeyCode::Escape),
        XK_Home => Some(VirtualKeyCode::Home),
        XK_Left => Some(VirtualKeyCode::Left),
        XK_Up => Some(VirtualKeyCode::Up),
        XK_Right => Some(VirtualKeyCode::Right),
        XK_Down => Some(VirtualKeyCode::Down),
        XK_Page_Up => Some(VirtualKeyCode::PageUp),
        XK_Page_Down => Some(VirtualKeyCode::PageDown),
        XK_End => Some(VirtualKeyCode::End),
        XK_Insert => Some(VirtualKeyCode::Insert),
        XK_Delete => Some(VirtualKeyCode::Delete),
        XK_space => Some(VirtualKeyCode::Space),
        // Fold shifted digit keysyms onto the base key so press+Shift / release stays symmetric.
        XK_0 | XK_parenright => Some(VirtualKeyCode::Key0),
        XK_1 | XK_exclam => Some(VirtualKeyCode::Key1),
        XK_2 | XK_at => Some(VirtualKeyCode::Key2),
        XK_3 | XK_numbersign => Some(VirtualKeyCode::Key3),
        XK_4 | XK_dollar => Some(VirtualKeyCode::Key4),
        XK_5 | XK_percent => Some(VirtualKeyCode::Key5),
        XK_6 | XK_asciicircum => Some(VirtualKeyCode::Key6),
        XK_7 | XK_ampersand => Some(VirtualKeyCode::Key7),
        XK_8 | XK_asterisk => Some(VirtualKeyCode::Key8),
        XK_9 | XK_parenleft => Some(VirtualKeyCode::Key9),
        XK_a | XK_A => Some(VirtualKeyCode::A),
        XK_b | XK_B => Some(VirtualKeyCode::B),
        XK_c | XK_C => Some(VirtualKeyCode::C),
        XK_d | XK_D => Some(VirtualKeyCode::D),
        XK_e | XK_E => Some(VirtualKeyCode::E),
        XK_f | XK_F => Some(VirtualKeyCode::F),
        XK_g | XK_G => Some(VirtualKeyCode::G),
        XK_h | XK_H => Some(VirtualKeyCode::H),
        XK_i | XK_I => Some(VirtualKeyCode::I),
        XK_j | XK_J => Some(VirtualKeyCode::J),
        XK_k | XK_K => Some(VirtualKeyCode::K),
        XK_l | XK_L => Some(VirtualKeyCode::L),
        XK_m | XK_M => Some(VirtualKeyCode::M),
        XK_n | XK_N => Some(VirtualKeyCode::N),
        XK_o | XK_O => Some(VirtualKeyCode::O),
        XK_p | XK_P => Some(VirtualKeyCode::P),
        XK_q | XK_Q => Some(VirtualKeyCode::Q),
        XK_r | XK_R => Some(VirtualKeyCode::R),
        XK_s | XK_S => Some(VirtualKeyCode::S),
        XK_t | XK_T => Some(VirtualKeyCode::T),
        XK_u | XK_U => Some(VirtualKeyCode::U),
        XK_v | XK_V => Some(VirtualKeyCode::V),
        XK_w | XK_W => Some(VirtualKeyCode::W),
        XK_x | XK_X => Some(VirtualKeyCode::X),
        XK_y | XK_Y => Some(VirtualKeyCode::Y),
        XK_z | XK_Z => Some(VirtualKeyCode::Z),
        XK_F1 => Some(VirtualKeyCode::F1),
        XK_F2 => Some(VirtualKeyCode::F2),
        XK_F3 => Some(VirtualKeyCode::F3),
        XK_F4 => Some(VirtualKeyCode::F4),
        XK_F5 => Some(VirtualKeyCode::F5),
        XK_F6 => Some(VirtualKeyCode::F6),
        XK_F7 => Some(VirtualKeyCode::F7),
        XK_F8 => Some(VirtualKeyCode::F8),
        XK_F9 => Some(VirtualKeyCode::F9),
        XK_F10 => Some(VirtualKeyCode::F10),
        XK_F11 => Some(VirtualKeyCode::F11),
        XK_F12 => Some(VirtualKeyCode::F12),
        XK_Shift_L => Some(VirtualKeyCode::LShift),
        XK_Shift_R => Some(VirtualKeyCode::RShift),
        XK_Control_L => Some(VirtualKeyCode::LControl),
        XK_Control_R => Some(VirtualKeyCode::RControl),
        XK_Alt_L | XK_Meta_L => Some(VirtualKeyCode::LAlt),
        XK_Alt_R | XK_Meta_R => Some(VirtualKeyCode::RAlt),
        XK_Super_L | XK_Hyper_L => Some(VirtualKeyCode::LWin),
        XK_Super_R | XK_Hyper_R => Some(VirtualKeyCode::RWin),
        // AltGr. X11 has no dedicated code for it; RAlt is where every other
        // backend lands the third-level shift.
        XK_ISO_Level3_Shift | XK_Mode_switch => Some(VirtualKeyCode::RAlt),
        XK_Caps_Lock | XK_Shift_Lock => Some(VirtualKeyCode::Capital),
        XK_Num_Lock => Some(VirtualKeyCode::Numlock),
        XK_Menu => Some(VirtualKeyCode::Apps),
        XK_Print => Some(VirtualKeyCode::Snapshot),
        XK_Sys_Req => Some(VirtualKeyCode::Sysrq),

        // Map both unshifted and shifted punctuation keysyms to the same code so Shift-modified
        // presses and unshifted releases always match in `pressed_virtual_keycodes`.
        XK_minus | XK_underscore => Some(VirtualKeyCode::Minus),
        XK_equal | XK_plus => Some(VirtualKeyCode::Equals),
        XK_comma | XK_less => Some(VirtualKeyCode::Comma),
        XK_period | XK_greater => Some(VirtualKeyCode::Period),
        XK_semicolon | XK_colon => Some(VirtualKeyCode::Semicolon),
        XK_apostrophe | XK_quotedbl => Some(VirtualKeyCode::Apostrophe),
        XK_grave | XK_asciitilde => Some(VirtualKeyCode::Grave),
        XK_bracketleft | XK_braceleft => Some(VirtualKeyCode::LBracket),
        XK_bracketright | XK_braceright => Some(VirtualKeyCode::RBracket),
        XK_backslash | XK_bar => Some(VirtualKeyCode::Backslash),
        XK_slash | XK_question => Some(VirtualKeyCode::Slash),

        // Keypad. Each key has two keysyms — the digit with Num Lock on, the
        // navigation function with it off — and both must fold to one code for
        // the same press/release symmetry reason.
        XK_KP_0 | XK_KP_Insert => Some(VirtualKeyCode::Numpad0),
        XK_KP_1 | XK_KP_End => Some(VirtualKeyCode::Numpad1),
        XK_KP_2 | XK_KP_Down => Some(VirtualKeyCode::Numpad2),
        XK_KP_3 | XK_KP_Page_Down => Some(VirtualKeyCode::Numpad3),
        XK_KP_4 | XK_KP_Left => Some(VirtualKeyCode::Numpad4),
        XK_KP_5 | XK_KP_Begin => Some(VirtualKeyCode::Numpad5),
        XK_KP_6 | XK_KP_Right => Some(VirtualKeyCode::Numpad6),
        XK_KP_7 | XK_KP_Home => Some(VirtualKeyCode::Numpad7),
        XK_KP_8 | XK_KP_Up => Some(VirtualKeyCode::Numpad8),
        XK_KP_9 | XK_KP_Page_Up => Some(VirtualKeyCode::Numpad9),
        XK_KP_Decimal | XK_KP_Delete => Some(VirtualKeyCode::NumpadDecimal),
        XK_KP_Separator => Some(VirtualKeyCode::NumpadComma),
        XK_KP_Enter => Some(VirtualKeyCode::NumpadEnter),
        XK_KP_Add => Some(VirtualKeyCode::NumpadAdd),
        XK_KP_Subtract => Some(VirtualKeyCode::NumpadSubtract),
        XK_KP_Multiply => Some(VirtualKeyCode::NumpadMultiply),
        XK_KP_Divide => Some(VirtualKeyCode::NumpadDivide),
        XK_KP_Equal => Some(VirtualKeyCode::NumpadEquals),
        XK_KP_Space => Some(VirtualKeyCode::Space),
        XK_KP_Tab => Some(VirtualKeyCode::Tab),

        // Multimedia and browser keys (table is shared with Wayland).
        XF86XK_AudioPlay | XF86XK_AudioPause => Some(VirtualKeyCode::PlayPause),
        XF86XK_AudioStop => Some(VirtualKeyCode::MediaStop),
        XF86XK_AudioPrev => Some(VirtualKeyCode::PrevTrack),
        XF86XK_AudioNext => Some(VirtualKeyCode::NextTrack),
        XF86XK_AudioMute => Some(VirtualKeyCode::Mute),
        XF86XK_AudioRaiseVolume => Some(VirtualKeyCode::VolumeUp),
        XF86XK_AudioLowerVolume => Some(VirtualKeyCode::VolumeDown),
        XF86XK_AudioMedia => Some(VirtualKeyCode::MediaSelect),
        XF86XK_HomePage => Some(VirtualKeyCode::WebHome),
        XF86XK_Search => Some(VirtualKeyCode::WebSearch),
        XF86XK_Favorites => Some(VirtualKeyCode::WebFavorites),
        XF86XK_Refresh => Some(VirtualKeyCode::WebRefresh),
        // Map `XF86XK_Back`/`Forward` to browser navigation rather than extra mouse buttons.
        XF86XK_Back => Some(VirtualKeyCode::WebBack),
        XF86XK_Forward => Some(VirtualKeyCode::WebForward),
        XF86XK_Stop => Some(VirtualKeyCode::WebStop),
        XF86XK_Mail => Some(VirtualKeyCode::Mail),
        XF86XK_MyComputer | XF86XK_Explorer => Some(VirtualKeyCode::MyComputer),
        XF86XK_Sleep => Some(VirtualKeyCode::Sleep),
        XF86XK_WakeUp => Some(VirtualKeyCode::Wake),
        XF86XK_PowerOff => Some(VirtualKeyCode::Power),

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use azul_core::window::KeyboardState;

    use super::*;

    type PressedKeyVks = std::collections::BTreeMap<u32, VirtualKeyCode>;

    // --- drag latch (C2) ---

    /// Hit test targeting one node in DOM 0.
    fn hit_on(node: usize) -> FullHitTest {
        use azul_core::hit_test::HitTestItem;
        let mut nodes = azul_core::hit_test::HitTest::empty();
        nodes.regular_hit_test_nodes.insert(
            NodeId::new(node),
            HitTestItem {
                point_in_viewport: LogicalPosition::zero(),
                point_relative_to_item: Default::default(),
                is_focusable: false,
                is_virtual_view_hit: None,
                hit_depth: 0,
            },
        );
        let mut hit = FullHitTest::empty(None);
        hit.hovered_nodes.insert(DomId { inner: 0 }, nodes);
        hit
    }

    /// Hit test containing an empty DOM entry (as returned for out-of-bounds positions).
    fn hit_on_nothing_but_carrying_a_dom() -> FullHitTest {
        let mut hit = FullHitTest::empty(None);
        hit.hovered_nodes
            .insert(DomId { inner: 0 }, azul_core::hit_test::HitTest::empty());
        hit
    }

    /// Dragging past the window edge retains the standing target instead of resetting on empty out-of-bounds hit tests.
    #[test]
    fn a_drag_leaving_the_window_keeps_its_target() {
        let standing = hit_on(7);
        assert_eq!(
            latched_hit_test(true, Some(&standing), FullHitTest::empty(None)),
            None,
            "the drag must keep the node it started on"
        );
        assert_eq!(
            latched_hit_test(true, Some(&standing), hit_on_nothing_but_carrying_a_dom()),
            None,
            "a hit test naming no node is just as empty as one carrying no DOM"
        );
    }

    /// Moving within the window during a drag still updates the drop target.
    #[test]
    fn a_drag_inside_the_window_still_follows_the_cursor() {
        let standing = hit_on(7);
        assert_eq!(
            latched_hit_test(true, Some(&standing), hit_on(9)),
            Some(hit_on(9))
        );
    }

    /// Releasing/moving outside with no button held clears the hover chain.
    #[test]
    fn a_plain_pointer_out_still_clears_the_hover_chain() {
        let standing = hit_on(7);
        assert_eq!(
            latched_hit_test(false, Some(&standing), FullHitTest::empty(None)),
            Some(FullHitTest::empty(None))
        );
    }

    /// A drag that started with no target does not latch onto an empty predecessor.
    #[test]
    fn a_drag_with_no_standing_target_does_not_latch() {
        assert_eq!(
            latched_hit_test(true, None, FullHitTest::empty(None)),
            Some(FullHitTest::empty(None))
        );
        let empty = FullHitTest::empty(None);
        assert_eq!(
            latched_hit_test(true, Some(&empty), FullHitTest::empty(None)),
            Some(FullHitTest::empty(None))
        );
    }

    /// Verifies that all hover-manager writes go through the drag latch.
    #[test]
    fn every_hover_manager_write_in_this_file_goes_through_the_latch() {
        let source = include_str!("events.rs");
        let body = source
            .split_once("mod tests {")
            .map_or(source, |(before, _)| before);

        assert!(
            body.matches("push_hit_test_latched").count() >= 3,
            "the latch must be defined and used at BOTH the hit-test update and the crossing-leave"
        );
        assert_eq!(
            body.matches(".push_hit_test(").count(),
            1,
            "exactly one raw hover_manager.push_hit_test may remain — the one INSIDE \
             push_hit_test_latched"
        );
    }

    fn press(state: &mut KeyboardState, map: &mut PressedKeyVks, keycode: u32, keysym: u32) {
        apply_key_state_change(
            state,
            map,
            keycode,
            keysym_to_virtual_keycode(keysym as KeySym),
            true,
        );
    }

    fn release(state: &mut KeyboardState, map: &mut PressedKeyVks, keycode: u32, keysym: u32) {
        apply_key_state_change(
            state,
            map,
            keycode,
            keysym_to_virtual_keycode(keysym as KeySym),
            false,
        );
    }

    /// Physical keys can emit different keysyms across modifier levels (e.g. `XK_at` vs `XK_q` for AltGr+Q).
    #[test]
    fn one_physical_key_can_report_two_different_codes() {
        assert_eq!(
            keysym_to_virtual_keycode(XK_at as KeySym),
            Some(VirtualKeyCode::Key2)
        );
        assert_eq!(
            keysym_to_virtual_keycode(XK_q as KeySym),
            Some(VirtualKeyCode::Q)
        );
        assert_eq!(
            keysym_to_virtual_keycode(XK_1 as KeySym),
            keysym_to_virtual_keycode(XK_exclam as KeySym),
            "the shifted digit row folds onto one code, which is why the digit case never needed \
             the press→code map"
        );
    }

    /// Releasing a key after its modifier lifts removes the `VirtualKeyCode` inserted on press.
    #[test]
    fn a_level_three_press_and_release_cancel_out() {
        // German keycode 24 = the Q key.
        const Q_KEYCODE: u32 = 24;
        let mut state = KeyboardState::default();
        let mut map = std::collections::BTreeMap::new();

        press(&mut state, &mut map, Q_KEYCODE, XK_at);
        assert!(state.is_key_down(VirtualKeyCode::Key2));

        release(&mut state, &mut map, Q_KEYCODE, XK_q);
        assert!(
            state.pressed_virtual_keycodes.as_ref().is_empty(),
            "the release must remove the code the PRESS inserted, not the one its own keysym \
             resolves to: {:?}",
            state.pressed_virtual_keycodes.as_ref()
        );
        assert!(state.pressed_scancodes.as_ref().is_empty());
        assert!(map.is_empty(), "the record must not outlive the key");
    }

    /// A release whose keysym maps to `None` still removes the pressed modifier recorded on press.
    #[test]
    fn a_release_that_resolves_to_nothing_still_lifts_the_modifier() {
        const CONTROL_KEYCODE: u32 = 37;
        let mut state = KeyboardState::default();
        let mut map = std::collections::BTreeMap::new();

        press(&mut state, &mut map, CONTROL_KEYCODE, XK_Control_L);
        assert!(state.ctrl_down());

        // A remapped/unbound level on the same physical key: no keysym the
        // table knows.
        release(&mut state, &mut map, CONTROL_KEYCODE, 0);
        assert!(
            !state.ctrl_down(),
            "Ctrl must come up when its physical key does — a latched modifier rewrites every \
             subsequent click and keystroke"
        );
    }

    /// Two simultaneously held keys are tracked independently per physical keycode.
    #[test]
    fn two_keys_held_at_once_are_tracked_per_keycode() {
        const Q_KEYCODE: u32 = 24;
        const ONE_KEYCODE: u32 = 10;
        let mut state = KeyboardState::default();
        let mut map = std::collections::BTreeMap::new();

        press(&mut state, &mut map, Q_KEYCODE, XK_at);
        press(&mut state, &mut map, ONE_KEYCODE, XK_exclam);
        assert_eq!(state.pressed_virtual_keycodes.as_ref().len(), 2);

        release(&mut state, &mut map, ONE_KEYCODE, XK_1);
        assert!(state.is_key_down(VirtualKeyCode::Key2));
        assert!(!state.is_key_down(VirtualKeyCode::Key1));

        release(&mut state, &mut map, Q_KEYCODE, XK_q);
        assert!(state.pressed_virtual_keycodes.as_ref().is_empty());
    }

    /// Unmapped keysyms insert neither a `VirtualKeyCode` nor a scancode, leaving no stale state on release.
    #[test]
    fn an_unresolvable_key_writes_nothing_and_undoes_nothing() {
        const SPARE_KEYCODE: u32 = 47;
        let mut state = KeyboardState::default();
        let mut map = std::collections::BTreeMap::new();

        press(&mut state, &mut map, SPARE_KEYCODE, 0);
        assert!(state.pressed_virtual_keycodes.as_ref().is_empty());
        assert!(state.pressed_scancodes.as_ref().is_empty());
        assert!(map.is_empty());

        // A live key held alongside it must survive the unresolvable release.
        press(&mut state, &mut map, 24, XK_q);
        release(&mut state, &mut map, SPARE_KEYCODE, 0);
        assert!(state.is_key_down(VirtualKeyCode::Q));
    }

    /// Releases without a recorded press entry fall back to translating their own keysym.
    #[test]
    fn a_release_without_a_recorded_press_falls_back_to_its_keysym() {
        let mut state = KeyboardState::default();
        let mut map = std::collections::BTreeMap::new();

        state
            .pressed_virtual_keycodes
            .insert_hm_item(VirtualKeyCode::LShift);
        release(&mut state, &mut map, 50, XK_Shift_L);
        assert!(!state.is_key_down(VirtualKeyCode::LShift));
    }

    fn vk(keysym: u32) -> Option<VirtualKeyCode> {
        keysym_to_virtual_keycode(keysym as KeySym)
    }

    /// Verifies punctuation keysyms used by common accelerators (`Ctrl+-`, `Ctrl+=`, `Ctrl+,`, `Ctrl+/`).
    #[test]
    fn the_punctuation_row_is_mapped() {
        assert_eq!(vk(XK_minus), Some(VirtualKeyCode::Minus));
        assert_eq!(vk(XK_equal), Some(VirtualKeyCode::Equals));
        assert_eq!(vk(XK_comma), Some(VirtualKeyCode::Comma));
        assert_eq!(vk(XK_period), Some(VirtualKeyCode::Period));
        assert_eq!(vk(XK_semicolon), Some(VirtualKeyCode::Semicolon));
        assert_eq!(vk(XK_apostrophe), Some(VirtualKeyCode::Apostrophe));
        assert_eq!(vk(XK_grave), Some(VirtualKeyCode::Grave));
        assert_eq!(vk(XK_bracketleft), Some(VirtualKeyCode::LBracket));
        assert_eq!(vk(XK_bracketright), Some(VirtualKeyCode::RBracket));
        assert_eq!(vk(XK_backslash), Some(VirtualKeyCode::Backslash));
        assert_eq!(vk(XK_slash), Some(VirtualKeyCode::Slash));
    }

    /// Verifies `XF86XK_*` constants match `XF86keysym.h` hex literals.
    #[test]
    fn the_multimedia_keysym_constants_match_xf86keysym_h() {
        for (constant, literal, name) in [
            (XF86XK_AudioLowerVolume, 0x1008ff11, "AudioLowerVolume"),
            (XF86XK_AudioMute, 0x1008ff12, "AudioMute"),
            (XF86XK_AudioRaiseVolume, 0x1008ff13, "AudioRaiseVolume"),
            (XF86XK_AudioPlay, 0x1008ff14, "AudioPlay"),
            (XF86XK_AudioStop, 0x1008ff15, "AudioStop"),
            (XF86XK_AudioPrev, 0x1008ff16, "AudioPrev"),
            (XF86XK_AudioNext, 0x1008ff17, "AudioNext"),
            (XF86XK_HomePage, 0x1008ff18, "HomePage"),
            (XF86XK_Mail, 0x1008ff19, "Mail"),
            (XF86XK_Search, 0x1008ff1b, "Search"),
            (XF86XK_Back, 0x1008ff26, "Back"),
            (XF86XK_Forward, 0x1008ff27, "Forward"),
            (XF86XK_Stop, 0x1008ff28, "Stop"),
            (XF86XK_Refresh, 0x1008ff29, "Refresh"),
            (XF86XK_PowerOff, 0x1008ff2a, "PowerOff"),
            (XF86XK_WakeUp, 0x1008ff2b, "WakeUp"),
            (XF86XK_Sleep, 0x1008ff2f, "Sleep"),
            (XF86XK_Favorites, 0x1008ff30, "Favorites"),
            (XF86XK_AudioPause, 0x1008ff31, "AudioPause"),
            (XF86XK_AudioMedia, 0x1008ff32, "AudioMedia"),
            (XF86XK_MyComputer, 0x1008ff33, "MyComputer"),
            (XF86XK_Explorer, 0x1008ff5d, "Explorer"),
        ] {
            assert_eq!(constant, literal, "XF86XK_{name} has the wrong value");
        }
    }

    /// Every transport-control key an ordinary keyboard has must resolve.
    #[test]
    fn the_media_transport_keys_map() {
        assert_eq!(vk(XF86XK_AudioPlay), Some(VirtualKeyCode::PlayPause));
        // Play and Pause are separate keysyms and one azul code: a keyboard
        // with a dedicated Pause key must not fall through to `None`.
        assert_eq!(vk(XF86XK_AudioPause), Some(VirtualKeyCode::PlayPause));
        assert_eq!(vk(XF86XK_AudioStop), Some(VirtualKeyCode::MediaStop));
        assert_eq!(vk(XF86XK_AudioPrev), Some(VirtualKeyCode::PrevTrack));
        assert_eq!(vk(XF86XK_AudioNext), Some(VirtualKeyCode::NextTrack));
        assert_eq!(vk(XF86XK_AudioMedia), Some(VirtualKeyCode::MediaSelect));
    }

    #[test]
    fn the_volume_keys_map() {
        assert_eq!(vk(XF86XK_AudioMute), Some(VirtualKeyCode::Mute));
        assert_eq!(vk(XF86XK_AudioRaiseVolume), Some(VirtualKeyCode::VolumeUp));
        assert_eq!(
            vk(XF86XK_AudioLowerVolume),
            Some(VirtualKeyCode::VolumeDown)
        );
    }

    /// `XF86XK_Back`/`Forward` map to browser navigation (`WebBack`/`WebForward`), not extra mouse buttons.
    #[test]
    fn the_browser_keys_map_to_the_web_family_not_the_mouse_one() {
        assert_eq!(vk(XF86XK_Back), Some(VirtualKeyCode::WebBack));
        assert_eq!(vk(XF86XK_Forward), Some(VirtualKeyCode::WebForward));
        assert_ne!(vk(XF86XK_Back), Some(VirtualKeyCode::NavigateBackward));
        assert_ne!(vk(XF86XK_Forward), Some(VirtualKeyCode::NavigateForward));
        assert_eq!(vk(XF86XK_HomePage), Some(VirtualKeyCode::WebHome));
        assert_eq!(vk(XF86XK_Search), Some(VirtualKeyCode::WebSearch));
        assert_eq!(vk(XF86XK_Favorites), Some(VirtualKeyCode::WebFavorites));
        assert_eq!(vk(XF86XK_Refresh), Some(VirtualKeyCode::WebRefresh));
        assert_eq!(vk(XF86XK_Stop), Some(VirtualKeyCode::WebStop));
    }

    /// Launch and power keys. `Explorer` folds onto `MyComputer`: both open
    /// the file manager, and the engine models one code for that.
    #[test]
    fn the_launch_and_power_keys_map() {
        assert_eq!(vk(XF86XK_Mail), Some(VirtualKeyCode::Mail));
        assert_eq!(vk(XF86XK_MyComputer), Some(VirtualKeyCode::MyComputer));
        assert_eq!(vk(XF86XK_Explorer), Some(VirtualKeyCode::MyComputer));
        assert_eq!(vk(XF86XK_Sleep), Some(VirtualKeyCode::Sleep));
        assert_eq!(vk(XF86XK_WakeUp), Some(VirtualKeyCode::Wake));
        assert_eq!(vk(XF86XK_PowerOff), Some(VirtualKeyCode::Power));
    }

    /// Deliberately unmapped keysyms inside the XF86 range (`Start`, `Calculator`, `AudioRecord`) return `None`.
    #[test]
    fn unmapped_xf86_keysyms_still_return_none() {
        assert_eq!(vk(0x1008ff1a), None, "XF86XK_Start is not mapped");
        assert_eq!(vk(0x1008ff1d), None, "XF86XK_Calculator is not mapped");
        assert_eq!(vk(0x1008ff1c), None, "XF86XK_AudioRecord is not mapped");
    }

    /// Plain and shifted forms of each key must resolve to the same `VirtualKeyCode` for press/release symmetry.
    #[test]
    fn every_shifted_form_folds_onto_its_unshifted_code() {
        for (plain, shifted, name) in [
            (XK_minus, XK_underscore, "minus/underscore"),
            (XK_equal, XK_plus, "equal/plus"),
            (XK_comma, XK_less, "comma/less"),
            (XK_period, XK_greater, "period/greater"),
            (XK_semicolon, XK_colon, "semicolon/colon"),
            (XK_apostrophe, XK_quotedbl, "apostrophe/quotedbl"),
            (XK_grave, XK_asciitilde, "grave/asciitilde"),
            (XK_bracketleft, XK_braceleft, "bracketleft/braceleft"),
            (XK_bracketright, XK_braceright, "bracketright/braceright"),
            (XK_backslash, XK_bar, "backslash/bar"),
            (XK_slash, XK_question, "slash/question"),
            (XK_1, XK_exclam, "1/exclam"),
            (XK_9, XK_parenleft, "9/parenleft"),
        ] {
            let (a, b) = (vk(plain), vk(shifted));
            assert!(a.is_some(), "{name}: the unshifted form must map");
            assert_eq!(a, b, "{name}: press and release must resolve to one code");
        }
    }

    /// Keypad digit and navigation keysyms both resolve to the same `VirtualKeyCode`.
    #[test]
    fn the_keypad_is_mapped_at_both_numlock_levels() {
        assert_eq!(vk(XK_KP_0), Some(VirtualKeyCode::Numpad0));
        assert_eq!(vk(XK_KP_Insert), Some(VirtualKeyCode::Numpad0));
        assert_eq!(vk(XK_KP_1), Some(VirtualKeyCode::Numpad1));
        assert_eq!(vk(XK_KP_End), Some(VirtualKeyCode::Numpad1));
        assert_eq!(vk(XK_KP_5), Some(VirtualKeyCode::Numpad5));
        assert_eq!(vk(XK_KP_Begin), Some(VirtualKeyCode::Numpad5));
        assert_eq!(vk(XK_KP_9), Some(VirtualKeyCode::Numpad9));
        assert_eq!(vk(XK_KP_Page_Up), Some(VirtualKeyCode::Numpad9));
        assert_eq!(vk(XK_KP_Decimal), Some(VirtualKeyCode::NumpadDecimal));
        assert_eq!(vk(XK_KP_Delete), Some(VirtualKeyCode::NumpadDecimal));
        assert_eq!(vk(XK_KP_Enter), Some(VirtualKeyCode::NumpadEnter));
        assert_eq!(vk(XK_KP_Add), Some(VirtualKeyCode::NumpadAdd));
        assert_eq!(vk(XK_KP_Subtract), Some(VirtualKeyCode::NumpadSubtract));
        assert_eq!(vk(XK_KP_Multiply), Some(VirtualKeyCode::NumpadMultiply));
        assert_eq!(vk(XK_KP_Divide), Some(VirtualKeyCode::NumpadDivide));
    }

    /// AltGr (`ISO_Level3_Shift` / `Mode_switch` -> `RAlt`), lock keys, and `Menu` are mapped.
    #[test]
    fn altgr_lock_keys_and_menu_are_mapped() {
        assert_eq!(vk(XK_ISO_Level3_Shift), Some(VirtualKeyCode::RAlt));
        assert_eq!(vk(XK_Mode_switch), Some(VirtualKeyCode::RAlt));
        assert_eq!(vk(XK_Num_Lock), Some(VirtualKeyCode::Numlock));
        assert_eq!(vk(XK_Caps_Lock), Some(VirtualKeyCode::Capital));
        assert_eq!(vk(XK_Shift_Lock), Some(VirtualKeyCode::Capital));
        assert_eq!(vk(XK_Menu), Some(VirtualKeyCode::Apps));
        assert_eq!(vk(XK_Print), Some(VirtualKeyCode::Snapshot));
    }

    /// A keysym the table does not know must stay `None`. Wayland's deleted
    /// copy of this table answered `Escape` instead, so every unmapped key
    /// dismissed menus.
    #[test]
    fn an_unknown_keysym_is_none_not_escape() {
        assert_eq!(vk(0), None);
        assert_eq!(vk(0x0100_0000), None);
    }

    fn text(keysym: u32) -> Option<String> {
        keysym_to_text(keysym as KeySym)
    }

    /// ASCII and Latin-1 keysyms decode directly to their Unicode code points (avoiding locale U+FFFD fallback).
    #[test]
    fn latin1_keysyms_are_their_own_characters() {
        assert_eq!(text(0x61).as_deref(), Some("a")); // XK_a
        assert_eq!(text(0x41).as_deref(), Some("A")); // XK_A
        assert_eq!(text(0x20).as_deref(), Some(" ")); // XK_space
        assert_eq!(text(0x7E).as_deref(), Some("~")); // XK_asciitilde
        assert_eq!(text(0xE4).as_deref(), Some("ä")); // XK_adiaeresis
        assert_eq!(text(0xDF).as_deref(), Some("ß")); // XK_ssharp
        assert_eq!(text(0xA7).as_deref(), Some("§")); // XK_section
    }

    /// `0x0100_0000 | U` is Unicode `U` by definition - how a keymap spells
    /// anything outside Latin-1 (the euro sign, Cyrillic, CJK) - and a
    /// surrogate is not a character even there.
    #[test]
    fn unicode_keysyms_carry_their_code_point() {
        assert_eq!(text(0x0100_20AC).as_deref(), Some("€"));
        assert_eq!(text(0x0100_0429).as_deref(), Some("Щ"));
        assert_eq!(text(0x0100_4E2D).as_deref(), Some("中"));
        assert_eq!(text(0x0100_D800), None);
    }

    /// Num Lock on: the keypad types what is printed on it.
    #[test]
    fn the_keypad_types_its_characters() {
        assert_eq!(text(0xFFB0).as_deref(), Some("0")); // XK_KP_0
        assert_eq!(text(0xFFB7).as_deref(), Some("7")); // XK_KP_7
        assert_eq!(text(0xFFAE).as_deref(), Some(".")); // XK_KP_Decimal
        assert_eq!(text(0xFFAB).as_deref(), Some("+")); // XK_KP_Add
        assert_eq!(text(0xFFAF).as_deref(), Some("/")); // XK_KP_Divide
        assert_eq!(text(0xFFBD).as_deref(), Some("=")); // XK_KP_Equal
    }

    /// Control, function, modifier, dead, numlock-off keypad, and unmapped legacy keysyms yield `None`.
    #[test]
    fn keys_that_type_nothing_stay_silent() {
        for keysym in [
            0xFF0D, // XK_Return
            0xFF08, // XK_BackSpace
            0xFF1B, // XK_Escape
            0xFF09, // XK_Tab
            0xFFBE, // XK_F1
            0xFFE1, // XK_Shift_L
            0xFE51, // XK_dead_acute
            0xFF95, // XK_KP_Home
            0x7F,   // DEL
            0x06C1, // XK_Cyrillic_a (legacy block)
            0,      // NoSymbol
        ] {
            assert_eq!(text(keysym), None, "keysym {keysym:#x}");
        }
    }

    fn masks(
        alt: std::ffi::c_uint,
        super_key: std::ffi::c_uint,
        altgr: std::ffi::c_uint,
    ) -> super::super::ModifierMasks {
        super::super::ModifierMasks {
            alt,
            super_key,
            altgr,
        }
    }

    /// Modifier bitmask updates do not add a phantom `LShift` while `RShift` is already held.
    #[test]
    fn a_held_right_modifier_grows_no_phantom_left_one() {
        let mut state = KeyboardState::default();
        state
            .pressed_virtual_keycodes
            .insert_hm_item(VirtualKeyCode::RShift);

        apply_modifier_mask_state(&mut state, masks(MOD1_MASK, MOD4_MASK, 0), SHIFT_MASK);
        assert!(
            !state.is_key_down(VirtualKeyCode::LShift),
            "the bitmask must not invent the side"
        );
        assert!(state.is_key_down(VirtualKeyCode::RShift));

        apply_modifier_mask_state(&mut state, masks(MOD1_MASK, MOD4_MASK, 0), 0);
        assert!(!state.shift_down(), "a cleared bit lifts BOTH sides");
    }

    /// When no side is recorded and a modifier bit is set, synthesize the left-side modifier key.
    #[test]
    fn a_set_bit_with_nothing_recorded_synthesizes_the_left_key() {
        let mut state = KeyboardState::default();
        apply_modifier_mask_state(&mut state, masks(MOD1_MASK, MOD4_MASK, 0), CONTROL_MASK);
        assert!(state.ctrl_down());
        assert!(state.is_key_down(VirtualKeyCode::LControl));
    }

    /// AltGr (`masks.altgr`) maps to `RAlt` independently of `masks.alt`.
    #[test]
    fn altgr_is_read_from_its_own_modifier_bit() {
        let m = masks(MOD1_MASK, MOD4_MASK, MOD5_MASK);
        let mut state = KeyboardState::default();

        apply_modifier_mask_state(&mut state, m, MOD5_MASK);
        assert!(state.is_key_down(VirtualKeyCode::RAlt));

        apply_modifier_mask_state(&mut state, m, 0);
        assert!(!state.alt_down());
    }

    /// Modifier bitmask decoding honors the queried per-keyboard `ModifierMasks` rather than hardcoded Mod1/Mod4.
    #[test]
    fn alt_follows_the_keyboards_own_modifier_map() {
        let m = masks(MOD3_MASK, MOD4_MASK, 0);
        let mut state = KeyboardState::default();

        apply_modifier_mask_state(&mut state, m, MOD1_MASK);
        assert!(!state.alt_down(), "Mod1 is not Alt on this keyboard");

        apply_modifier_mask_state(&mut state, m, MOD3_MASK);
        assert!(state.alt_down());
    }

    /// Retries into a heap buffer when `XBufferOverflow` reports a commit exceeding the 32-byte stack buffer.
    #[test]
    fn an_ime_commit_larger_than_the_stack_buffer_is_not_dropped() {
        let phrase = "\u{3053}\u{308c}\u{306f}\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{9577}\u{3044}\\
                      u{6587}\u{7ae0}\u{3067}\u{3059}";
        let bytes = phrase.as_bytes().to_vec();
        assert!(bytes.len() > 32, "the premise: the commit must overflow");

        let mut calls = 0usize;
        let (text, keysym) = lookup_string_with(|buf, len, ks, st| {
            calls += 1;
            unsafe {
                *ks = XK_a as KeySym;
                if (len as usize) < bytes.len() {
                    *st = XBufferOverflow;
                    return bytes.len() as i32;
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr() as *const c_char, buf, bytes.len());
                *st = XLookupChars;
            }
            bytes.len() as i32
        });

        assert_eq!(calls, 2, "the overflow must be retried into a heap buffer");
        assert_eq!(text.as_deref(), Some(phrase));
        assert_eq!(keysym, Some(XK_a as KeySym));
    }

    /// The ordinary case must not pay for the retry, and the text is sliced by
    /// the returned count rather than by a NUL that Xlib need not write.
    #[test]
    fn a_short_commit_takes_one_call_and_is_sliced_by_count() {
        let mut calls = 0usize;
        let (text, _) = lookup_string_with(|buf, _len, ks, st| {
            calls += 1;
            unsafe {
                *ks = XK_a as KeySym;
                std::ptr::copy_nonoverlapping(b"ab".as_ptr() as *const c_char, buf, 2);
                *st = XLookupChars;
            }
            2
        });
        assert_eq!(calls, 1);
        assert_eq!(text.as_deref(), Some("ab"));
    }

    /// Keysym-only lookups (`XLookupKeySym`) ignore the uninitialized character buffer and return `None` text.
    #[test]
    fn a_keysym_only_lookup_yields_no_text() {
        let (text, keysym) = lookup_string_with(|_buf, _len, ks, st| {
            unsafe {
                *ks = XK_Escape as KeySym;
                *st = XLookupKeySym;
            }
            0
        });
        assert_eq!(text, None);
        assert_eq!(keysym, Some(XK_Escape as KeySym));
    }

    /// An input method that reports a second overflow lied about the size;
    /// returning the untouched heap buffer as text would emit NUL bytes.
    #[test]
    fn a_lying_input_method_produces_no_text() {
        let (text, _) = lookup_string_with(|_buf, _len, ks, st| {
            unsafe {
                *ks = XK_a as KeySym;
                *st = XBufferOverflow;
            }
            64
        });
        assert_eq!(text, None);
    }
}
