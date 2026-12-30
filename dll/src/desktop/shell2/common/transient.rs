//! Shell-side window management for `<transient-window>` popups, dialogs, and tear-off panels.
//!
//! `azul_layout::transient` discovers open `<transient-window>` nodes, lays out each subtree under
//! its own `DomId`, and reconciles changes across rebuilds. This module maps them onto `Menu` /
//! `Dialog` child windows (`PlatformWindow::queue_window_create`) backed by the parent's extracted
//! subtree (`azul_core::transient::extract_subtree_as_dom`).
//!
//! - Mailbox: parent and popup share a [`TransientWindowData`] inside `RefAny` (needed because
//!   Wayland `xdg_popup` has no registered window ID) and wake all windows after writes.
//! - Light dismiss: popups close on Escape (`dismiss=outside|escape`) or focus loss
//!   (`dismiss=outside|outside-only`); parent presses outside the anchor dismiss popups
//!   edge-triggered and fire `ComponentEventFilter::Dismissed`.
//! - Tear-off: popups handle `-azul-app-region: drag` locally and report parent-relative drop
//!   coordinates to `LayoutWindow::drop_transient_window`.

use alloc::{sync::Arc, vec::Vec};

use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo},
    dom::{Dom, DomId},
    geom::{LogicalPosition, LogicalRect, LogicalSize, PhysicalPosition},
    id::NodeId,
    refany::{OptionRefAny, RefAny},
    task::ThreadId,
    transient::{TransientAnchor, TransientDismiss, TransientTearoff},
    window::{
        VirtualKeyCode, WindowBackgroundMaterial, WindowDecorations, WindowPosition, WindowType,
    },
};
use azul_layout::{
    managers::clipboard::AppCopy,
    placement::{screen_for_anchor, FloatingPlacement, ScreenPoint, ScreenRects, WindowToScreen},
    thread::Thread,
    transient::{OpenTransientWindow, TransientPlacement},
    transient_surface::SurfacePicture,
    window::LayoutWindow,
    window_state::{FullWindowState, WindowCreateOptions},
};

use super::debug_server::LogCategory;
use crate::{log_debug, log_warn};

/// Shared between a parent window and one of its popups -- see the module doc.
#[derive(Debug, Clone)]
pub struct TransientWindowData {
    /// The parent's registry id, as `WindowCreateOptions::parent_window_id`.
    pub parent_window_id: u64,
    /// Identity in the parent's manager: the id the content is laid out under.
    pub content_dom: DomId,
    /// Anchor rect + edge + dismiss policy, from the parent's last layout.
    pub placement: TransientPlacement,
    /// The rule the popup is placed by (`TransientPlacement::floating`), in the
    /// parent's coordinates: what a Wayland compositor's positioner is handed,
    /// and what `origin` is resolved from everywhere else.
    pub floating: FloatingPlacement,
    /// Scale factor from parent logical px to backend screen units (`WindowPosition` units); 1
    /// when the parent has no screen mapping.
    pub screen_scale: f32,
    /// What the parent measured the content at; the popup window's size.
    pub content_size: LogicalSize,
    /// The extracted subtree the popup lays out. Replaced by the parent on
    /// every pass where it changed.
    pub content: Dom,
    /// Bumped whenever the parent replaces `content`/`placement`.
    pub generation: u64,
    /// Parent -> popup: close yourself on your next pass.
    pub closed: bool,
    /// Popup -> parent: user dismissed the popup (already closing).
    pub dismissed: bool,
    /// Window top-left in parent logical coordinates (resolved placement for popups, drop origin
    /// for torn-off toplevels), updated live during tear-off drags.
    pub origin: LogicalPosition,
    /// Popup -> popup: the `origin` a dialog's window was last put at. The system reports the place
    /// of a window it manages back in screen coordinates, so the window's own state does not say
    /// whether the parent asked for another place since.
    pub placed_at: LogicalPosition,
    /// This window is a torn-off toplevel, not a popup on its anchor.
    pub torn: bool,
    /// Inherited `:focus-visible` bit of the opener element (`true` for keyboard activation,
    /// `false` for pointer activation) so the popup's autofocused control shows a focus ring
    /// across the separate OS window boundary.
    pub focus_visible: bool,
    /// Popup -> popup: tear-off drag in progress (see [`TearDrag`]).
    pub drag: Option<TearDrag>,
    /// Popup -> parent: tear-off drag ended; parent decides dock vs. tear-off.
    pub drop: Option<TearDropReport>,
    /// Parent -> popup: marks a live drag proxy driven by the parent's ongoing tear gesture. While
    /// set, the window tracks `origin` every frame even though `torn` is true. Cleared on drop.
    pub following: bool,
    /// Parent -> popup: keyboard transitions received by the parent while this popup held focus,
    /// oldest first, for replay through the popup's pipeline (see [`forward_key`]).
    pub forwarded_keys: Vec<ForwardedKey>,
    /// Parent -> popup: whether opening transfers focus (pickers) or leaves it on the invoker
    /// (combobox lists; see `azul_layout::transient::transient_takes_focus`).
    pub takes_focus: bool,
    /// Popup -> popup: autofocus of the first control has run once (subsequent focus clears stay
    /// cleared across rebuilds).
    pub autofocused: bool,
    /// Popup -> parent: a callback in this popup called `CallbackInfo::close_window` on its owner
    /// ([`post_close_owner`]), consumed on the parent's next sync ([`SyncOutcome::close_owner`]).
    pub close_owner: bool,
    /// Popup -> parent: threads started in this popup (`CallbackInfo::add_thread`) that belong to
    /// the owner and must outlive the popup ([`post_owner_thread`], [`SyncOutcome::threads`]).
    pub owner_threads: Vec<(ThreadId, Thread)>,
    /// Popup to parent: the last copy a callback in this popup asked for ([`post_app_copy`],
    /// [`SyncOutcome::app_copy`]).
    pub app_copy: Option<AppCopy>,
    /// Popup to parent: the last frame this popup painted, for a screenshot of the parent
    /// ([`publish_frame`]). Only a window a script can ask about publishes it.
    pub frame: Option<SurfacePicture>,
    /// Popup to parent: the pictures of the windows this popup holds open ([`publish_nested`]).
    /// They stand in the coordinates of the popup.
    pub nested: Vec<SurfacePicture>,
    /// Popup to parent, in a scripted run: an animation of the popup, or of a window it holds open, has
    /// not ended ([`publish_motion`]).
    pub moves: bool,
}

/// Keyboard transition received by a parent while its popup held keyboard focus.
///
/// X11 override-redirect popups never receive input focus (and Wayland forwards in `handle_key`),
/// so the parent forwards transitions here instead of running its own handlers. macOS and Win32
/// make focus-taking popups the key window natively.
#[derive(Debug, Clone, PartialEq)]
pub struct ForwardedKey {
    /// Parent's keyboard state after the transition; adopted so the popup's diff emits `KeyDown`,
    /// `KeyUp`, and `ModifiersChanged` identically to a key window.
    pub keyboard: azul_core::window::KeyboardState,
    /// Parent's previous current key, preserving auto-repeat transitions (`None` -> key on X11)
    /// when diffing in the popup.
    pub previous_key: azul_core::window::OptionVirtualKeyCode,
    /// Text the key typed, as the parent's input method resolved it.
    pub text: Option<String>,
}

/// A tear-off drag in progress, inside the popup window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TearDrag {
    /// Where the pointer was, in the popup's own coordinates, when the drag
    /// began. The window is moved so that the pointer stays there.
    pub press_local: LogicalPosition,
    /// The window's origin (parent coordinates) when the drag began.
    pub origin_at_press: LogicalPosition,
}

/// Tear-off drag end coordinates in the parent's logical coordinate space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TearDropReport {
    /// The window's top-left.
    pub origin: LogicalPosition,
    /// The pointer.
    pub cursor: LogicalPosition,
}

impl TransientWindowData {
    /// The popup's layout callback reads this out of its ctx.
    fn from_ctx(ctx: &OptionRefAny) -> Option<RefAny> {
        let OptionRefAny::Some(r) = ctx else {
            return None;
        };
        let mut probe = r.clone();
        let is_ours = probe.downcast_ref::<Self>().is_some();
        is_ours.then(|| r.clone())
    }
}

/// Popup layout callback returning the parent's extracted subtree.
extern "C" fn transient_layout_callback(_data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let ctx = info.get_ctx();
    let Some(mut mailbox) = TransientWindowData::from_ctx(&ctx) else {
        log_debug!(
            LogCategory::Window,
            "[transient] popup layout callback has no TransientWindowData ctx"
        );
        return Dom::create_div();
    };
    let Some(data) = mailbox.downcast_ref::<TransientWindowData>() else {
        return Dom::create_div();
    };
    data.content.clone()
}

/// Is this window a transient popup? Its mailbox, if so.
#[must_use]
pub fn mailbox_of(state: &FullWindowState) -> Option<RefAny> {
    TransientWindowData::from_ctx(&state.layout_callback.ctx)
}

/// Returns `true` if the parent opened this popup from keyboard-indicated focus
/// ([`TransientWindowData::focus_visible`]); `false` for non-transient windows.
#[must_use]
pub fn opened_with_visible_focus(state: &FullWindowState) -> bool {
    mailbox_of(state)
        .and_then(|m| read(&m, |d| d.focus_visible))
        .unwrap_or(false)
}

/// Does this popup take focus when it opens? `true` for a window that is not
/// a transient at all. See [`TransientWindowData::takes_focus`].
#[must_use]
pub fn popup_takes_focus(state: &FullWindowState) -> bool {
    mailbox_of(state)
        .and_then(|m| read(&m, |d| d.takes_focus))
        .unwrap_or(true)
}

/// Returns `true` if this popup has already autofocused its first control (or is non-transient).
#[must_use]
pub fn popup_autofocused(state: &FullWindowState) -> bool {
    mailbox_of(state)
        .and_then(|m| read(&m, |d| d.autofocused))
        .unwrap_or(true)
}

/// Record that this popup's one autofocus has happened.
pub fn mark_popup_autofocused(state: &FullWindowState) {
    if let Some(m) = mailbox_of(state) {
        write(&m, |d| d.autofocused = true);
    }
}

/// The mailbox of the popup that holds `lw`'s keyboard (see
/// `LayoutWindow::transient_keyboard_owner`), once its window exists.
#[must_use]
pub fn keyboard_owner_mailbox(lw: &LayoutWindow) -> Option<RefAny> {
    match &lw.transient_keyboard_owner()?.surface {
        OptionRefAny::Some(m) => Some(m.clone()),
        OptionRefAny::None => None,
    }
}

/// The mailbox of the open popup that leaves focus on its invoker (a
/// combobox's list, see `LayoutWindow::transient_list_popup`), once its
/// window exists.
#[must_use]
pub fn list_popup_mailbox(lw: &LayoutWindow) -> Option<RefAny> {
    match &lw.transient_list_popup()?.surface {
        OptionRefAny::Some(m) => Some(m.clone()),
        OptionRefAny::None => None,
    }
}

/// Keys routed to an open list popup while its invoker keeps text-editing focus.
#[must_use]
pub const fn is_list_navigation_key(key: VirtualKeyCode) -> bool {
    matches!(
        key,
        VirtualKeyCode::Up
            | VirtualKeyCode::Down
            | VirtualKeyCode::PageUp
            | VirtualKeyCode::PageDown
            | VirtualKeyCode::Home
            | VirtualKeyCode::End
            | VirtualKeyCode::Return
            | VirtualKeyCode::NumpadEnter
    )
}

/// Cross-backend routing target for a parent keyboard transition while popups are open
/// (`PlatformWindow::forward_keys_to_popup`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParentKeyRoute {
    /// The parent's own key: it runs through the parent's pass.
    Parent,
    /// The key of the popup that holds the keyboard (a picker): forwarded
    /// with the text it typed; the parent's pass does not see it.
    KeyboardOwner,
    /// Navigation key for the open list popup (e.g. combobox options); invoker keeps focus and
    /// all other keys.
    ListPopup,
}

/// Decides [`ParentKeyRoute`] given whether a focus-taking popup (`keyboard_owner`) or list popup
/// (`list_popup`) is open and whether the backend routes focus-taking popup keys natively
/// (`PlatformWindow::popups_route_keys_natively`).
///
/// When `native` is true (macOS, Win32, Wayland grab), keys reaching the parent were intended for
/// the parent; list popups never take key-window status, so their navigation keys always route here.
#[must_use]
pub fn parent_key_route(
    keyboard_owner: bool,
    list_popup: bool,
    native: bool,
    key: Option<VirtualKeyCode>,
) -> ParentKeyRoute {
    if keyboard_owner {
        return if native {
            ParentKeyRoute::Parent
        } else {
            ParentKeyRoute::KeyboardOwner
        };
    }
    if list_popup && key.is_some_and(is_list_navigation_key) {
        return ParentKeyRoute::ListPopup;
    }
    ParentKeyRoute::Parent
}

/// Forwards one keyboard transition to the popup behind `mailbox` for replay on its next pass
/// ([`take_forwarded_keys`]); returns `false` if the parent already closed the popup.
pub fn forward_key(mailbox: &RefAny, key: ForwardedKey) -> bool {
    if read(mailbox, |d| d.closed).unwrap_or(true) {
        return false;
    }
    write(mailbox, |d| d.forwarded_keys.push(key))
}

/// Popup side: the keys the parent forwarded since the last call, oldest
/// first. Empty for a window that is not a transient.
pub fn take_forwarded_keys(state: &FullWindowState) -> Vec<ForwardedKey> {
    let Some(m) = mailbox_of(state) else {
        return Vec::new();
    };
    let mut taken = Vec::new();
    write(&m, |d| taken = core::mem::take(&mut d.forwarded_keys));
    taken
}

/// Popup side: are there forwarded keys this popup has not replayed yet?
#[must_use]
pub fn has_forwarded_keys(state: &FullWindowState) -> bool {
    mailbox_of(state)
        .and_then(|m| read(&m, |d| !d.forwarded_keys.is_empty()))
        .unwrap_or(false)
}

/// Read a field off a mailbox without holding the borrow.
fn read<T>(mailbox: &RefAny, f: impl FnOnce(&TransientWindowData) -> T) -> Option<T> {
    let mut m = mailbox.clone();
    let d = m.downcast_ref::<TransientWindowData>()?;
    Some(f(&d))
}

/// Write to a mailbox. Returns `false` if it is not a transient mailbox.
fn write(mailbox: &RefAny, f: impl FnOnce(&mut TransientWindowData)) -> bool {
    let mut m = mailbox.clone();
    let Some(mut d) = m.downcast_mut::<TransientWindowData>() else {
        return false;
    };
    f(&mut d);
    true
}

/// Builds child `WindowCreateOptions` and the shared mailbox for a newly opened popup.
///
/// Uses `WindowType::Menu` so all backends create a borderless, always-on-top, parent-owned popup
/// (X11 override-redirect + `_NET_WM_WINDOW_TYPE_POPUP_MENU`, Wayland `xdg_popup`), sized upfront
/// without a 1x1 `size_to_content` pass (required by Wayland positioners). `screens` are supplied
/// in parent logical px ([`screens_seen_from`]) so edge clamping is deterministic in tests.
#[must_use]
pub fn popup_create_options(
    parent_window_id: u64,
    parent: &FullWindowState,
    open: &OpenTransientWindow,
    content: Dom,
    cursor: Option<LogicalPosition>,
    focus_visible: bool,
    window: Option<WindowToScreen>,
    screens: &[ScreenRects],
) -> (WindowCreateOptions, RefAny) {
    let size = open.content_size;
    let floating = open.placement.floating(cursor);
    let origin = open.placement.resolve_within(
        size,
        cursor,
        popup_bounds(screens, parent.size.dimensions, floating.anchor),
    );
    let screen_scale = window.map_or(1.0, |w| w.scale);

    let mailbox = RefAny::new(TransientWindowData {
        parent_window_id,
        content_dom: open.content_dom,
        placement: open.placement,
        floating,
        screen_scale,
        content_size: size,
        content,
        generation: 0,
        closed: false,
        dismissed: false,
        origin,
        placed_at: origin,
        torn: false,
        focus_visible,
        drag: None,
        drop: None,
        following: false,
        forwarded_keys: Vec::new(),
        takes_focus: true,
        autofocused: false,
        close_owner: false,
        owner_threads: Vec::new(),
        app_copy: None,
        frame: None,
        nested: Vec::new(),
        moves: false,
    });

    // Titled as its parent until the caller knows better: a popup is part
    // of the window that opened it (the sync titles it by its node).
    let mut window_state = popup_window_state(
        parent.title.as_str(),
        "azul-transient",
        size,
        relative_position(origin, screen_scale),
    );
    window_state.size.dpi = parent.size.dpi;
    window_state.mode = parent.mode;
    // `material="transparent"` (or a clip mask on the node): the frame
    // clears to transparent and whatever the content leaves at alpha 0 is
    // not window - clicks fall through, the corners are really round.
    window_state.flags.background_material = open.placement.material;
    window_state.layout_callback = LayoutCallback {
        cb: transient_layout_callback,
        ctx: OptionRefAny::Some(mailbox.clone()),
    };

    let options = WindowCreateOptions {
        window_state,
        size_to_content: false,
        renderer: None.into(),
        // Seeded in the parent's mode, not the desktop's: the window is
        // cleared to that mode's background before its first frame, so a
        // dialog over a dark window does not flash white.
        mode: azul_core::window::OptionDarkLightMode::Some(parent.mode),
        create_callback: None.into(),
        hot_reload: false,
        owned: false,
        parent_window_id,
        background_color_light: azul_css::props::basic::OptionColorU::None,
        background_color_dark: azul_css::props::basic::OptionColorU::None,
    };
    (options, mailbox)
}

/// Builds `WindowCreateOptions` for a torn-off transient window using the same `Menu`-type,
/// borderless, `RelativeToParentWindow` path as popups so per-pixel alpha and parent-relative
/// positioning work identically across backends (a `Normal` toplevel lacked both on macOS).
#[must_use]
pub fn toplevel_create_options(
    parent_window_id: u64,
    parent: &FullWindowState,
    open: &OpenTransientWindow,
    content: Dom,
    title: &str,
    focus_visible: bool,
    window: Option<WindowToScreen>,
) -> (WindowCreateOptions, RefAny) {
    let size = open.content_size;
    let origin = open
        .torn
        .unwrap_or_else(|| open.placement.resolve(size, None));
    let screen_scale = window.map_or(1.0, |w| w.scale);

    let mailbox = RefAny::new(TransientWindowData {
        parent_window_id,
        content_dom: open.content_dom,
        placement: open.placement,
        floating: open.placement.floating(None),
        screen_scale,
        content_size: size,
        content,
        generation: 0,
        closed: false,
        dismissed: false,
        origin,
        placed_at: origin,
        torn: true,
        focus_visible,
        drag: None,
        drop: None,
        // Set true by the parent's drag handler on the first move after an
        // inline tear, so the proxy follows the cursor from drag start.
        following: false,
        forwarded_keys: Vec::new(),
        takes_focus: true,
        autofocused: false,
        close_owner: false,
        owner_threads: Vec::new(),
        app_copy: None,
        frame: None,
        nested: Vec::new(),
        moves: false,
    });

    // Use the borderless, parent-relative `Menu` popup setup rather than a `Normal` toplevel so
    // Wayland positioning and per-pixel alpha for rounded corners work across all backends.
    let mut window_state = popup_window_state(
        title,
        "azul-transient-torn",
        size,
        relative_position(origin, screen_scale),
    );
    window_state.size.dpi = parent.size.dpi;
    window_state.mode = parent.mode;
    window_state.flags.background_material = open.placement.material;
    // Torn-off panels stay borderless and parent-relative, but do not float above other windows.
    window_state.flags.is_always_on_top = false;
    window_state.layout_callback = LayoutCallback {
        cb: transient_layout_callback,
        ctx: OptionRefAny::Some(mailbox.clone()),
    };

    let options = WindowCreateOptions {
        window_state,
        size_to_content: false,
        renderer: None.into(),
        // Seeded in the parent's mode, not the desktop's: the window is
        // cleared to that mode's background before its first frame, so a
        // dialog over a dark window does not flash white.
        mode: azul_core::window::OptionDarkLightMode::Some(parent.mode),
        create_callback: None.into(),
        hot_reload: false,
        owned: false,
        parent_window_id,
        background_color_light: azul_css::props::basic::OptionColorU::None,
        background_color_dark: azul_css::props::basic::OptionColorU::None,
    };
    (options, mailbox)
}

/// Work area of the screen containing `anchor` in parent coordinates, falling back to the
/// parent's bounds when screen geometry is unavailable (e.g. Wayland).
fn popup_bounds(
    screens: &[ScreenRects],
    parent_size: LogicalSize,
    anchor: LogicalRect,
) -> LogicalRect {
    screen_for_anchor(anchor, screens)
        .unwrap_or_else(|| LogicalRect::new(LogicalPosition::zero(), parent_size))
}

// The room a popup is measured in - the screen its anchor is on, less a margin - and the title bar
// a window of its own takes from it are the ENGINE's (`azul_layout::transient_reconcile`): the one
// reconcile pass runs for every shell, and for a phone's overlays too.
pub use azul_layout::transient_reconcile::{
    content_room, popup_room, transient_has_titlebar, transient_window_title, POPUP_SCREEN_MARGIN,
};

/// Screens in `window`'s logical px; empty when unmapped (Wayland, headless, or off-main-thread
/// macOS layout).
#[must_use]
pub fn screens_seen_from(window: Option<WindowToScreen>) -> Vec<ScreenRects> {
    window.map_or_else(Vec::new, |window| {
        window.screens(&crate::desktop::display::desktop_screens())
    })
}

/// Base `FullWindowState` shared by transient popups and window-based fallback menus:
/// borderless, always-on-top `Menu` type (X11 override-redirect + `_NET_WM_WINDOW_TYPE_POPUP_MENU`,
/// Wayland `xdg_popup`), non-resizable, positioned via `RelativeToParentWindow`
/// ([`relative_position`]).
#[must_use]
pub fn popup_window_state(
    title: &str,
    window_id: &str,
    size: LogicalSize,
    position: WindowPosition,
) -> FullWindowState {
    let mut window_state = FullWindowState::default();
    window_state.flags.window_type = WindowType::Menu;
    window_state.flags.is_always_on_top = true;
    window_state.flags.is_visible = true;
    window_state.flags.decorations = WindowDecorations::None;
    window_state.flags.is_resizable = false;
    window_state.title = title.into();
    window_state.window_id = window_id.into();
    window_state.size.dimensions = size;
    window_state.position = position;
    {
        use azul_core::window::{AzStringPair, StringPairVec};
        let lin = &mut window_state.platform_specific_options.linux_options;
        lin.x11_override_redirect = true;
        lin.x11_wm_classes = StringPairVec::from_vec(alloc::vec![AzStringPair {
            key: window_id.into(),
            value: "Azul".into(),
        }]);
    }
    window_state
}

/// Configures a popup as a `Dialog` window ordered above its parent (X11 skips override-redirect, so
/// the window manager gives it the keyboard and keeps it above the window it belongs to).
fn as_dialog_window(window_state: &mut FullWindowState, title: &str) {
    window_state.flags.window_type = WindowType::Dialog;
    window_state.flags.is_always_on_top = false;
    window_state.flags.is_resizable = false;
    window_state.title = title.into();
    window_state
        .platform_specific_options
        .linux_options
        .x11_override_redirect = false;
}

/// Converts a newly opened transient window into a `Dialog` when its anchor says so, or when it asks
/// for a title bar.
fn style_transient_window(
    window_state: &mut FullWindowState,
    anchor: TransientAnchor,
    titled: bool,
    title: &str,
) {
    if titled {
        // An opaque framed window of its own, which the user moves by its title bar.
        as_dialog_window(window_state, title);
        window_state.flags.decorations = WindowDecorations::Normal;
        window_state.flags.background_material = WindowBackgroundMaterial::Opaque;
    } else if anchor == TransientAnchor::Dialog {
        // The dialog of its parent: borderless, its content is the whole window (the material is
        // the node's, so rounded corners are the window's), and it stays where it was put over the
        // parent ([`attached_dialog_position`]).
        as_dialog_window(window_state, title);
        window_state.flags.decorations = WindowDecorations::None;
    }
}

/// Where the window behind `state` belongs, if it is a dialog that hangs on its parent: at the same
/// place over the parent, wherever that goes. `None` for every other window - a popup is closed or
/// placed again by its parent, a dialog with a title bar is where the user moved it. A shell whose
/// system does not move owned windows along (Windows, X11) puts the dialog there when the parent
/// moved.
#[must_use]
pub fn attached_dialog_position(state: &FullWindowState) -> Option<WindowPosition> {
    let mailbox = mailbox_of(state)?;
    let (origin, scale, closed) = read(&mailbox, |d| (d.origin, d.screen_scale, d.closed))?;
    (is_attached_dialog(state) && !closed).then(|| relative_position(origin, scale))
}

/// Whether the window behind `state` is a dialog that hangs on its parent: a dialog without the
/// system's title bar, so nothing but its parent moves it.
#[must_use]
pub fn is_attached_dialog(state: &FullWindowState) -> bool {
    state.flags.window_type == WindowType::Dialog
        && state.flags.decorations == WindowDecorations::None
        && mailbox_of(state)
            .and_then(|m| read(&m, |d| !d.torn && d.placement.anchor == TransientAnchor::Dialog))
            .unwrap_or(false)
}

/// Popup side: the window was put at the place the parent last wrote ([`PopupAction::Place`]).
pub fn mark_placed(state: &FullWindowState) {
    if let Some(m) = mailbox_of(state) {
        write(&m, |d| d.placed_at = d.origin);
    }
}

/// Where a dialog goes that is open already and changed: `resolved` is the middle of the parent.
///
/// It is centred again when the parent changed (`anchor` against `was_at`, the parent's own rect).
/// When its content did, its top edge stays where it is, so the title and the fields do not jump under
/// the pointer, and it moves up only as far as its last row of buttons needs to stay on the screen
/// (`bounds`).
fn dialog_origin(
    size: LogicalSize,
    resolved: LogicalPosition,
    was_at: (LogicalPosition, LogicalRect),
    anchor: LogicalRect,
    bounds: LogicalRect,
) -> LogicalPosition {
    let (origin, old_anchor) = was_at;
    if old_anchor != anchor {
        return resolved;
    }
    let lowest = bounds.origin.y + bounds.size.height - POPUP_SCREEN_MARGIN - size.height;
    let highest = bounds.origin.y + POPUP_SCREEN_MARGIN;
    LogicalPosition::new(resolved.x, origin.y.min(lowest.max(highest)))
}

/// What the parent's sync step wants the shell to do afterwards.
#[derive(Debug, Default)]
pub struct SyncOutcome {
    /// Popups to create, in order.
    pub create: Vec<WindowCreateOptions>,
    /// A mailbox was written: every window must be woken to read it.
    pub wake_all: bool,
    /// A callback in one of the popups closed "the window" - the parent
    /// ([`post_close_owner`]): the shell asks the parent to close.
    pub close_owner: bool,
    /// Threads callbacks in the popups started ([`post_owner_thread`]): the
    /// shell adds them to the parent.
    pub threads: Vec<(ThreadId, Thread)>,
    /// The last copy a callback in one of the popups asked for ([`post_app_copy`]): the callbacks of the parent hear its
    /// answer.
    pub app_copy: Option<AppCopy>,
}

impl SyncOutcome {
    fn is_empty(&self) -> bool {
        self.create.is_empty()
            && !self.wake_all
            && !self.close_owner
            && self.threads.is_empty()
            && self.app_copy.is_none()
    }
}

/// Reconciles the engine's popup state with OS child windows after a parent layout pass
/// (no-op unless the window has or had popups):
/// 1. Close popups that posted `dismissed` and queue `Dismissed`.
/// 2. Create windows for newly opened popups.
/// 3. Push updated content/placement to still-open popups.
/// 4. Mark closed popups' mailboxes `closed`.
pub fn sync_parent(
    parent_window_id: u64,
    parent_state: &FullWindowState,
    lw: &mut LayoutWindow,
    window: Option<WindowToScreen>,
    focus_trace: bool,
) -> SyncOutcome {
    let mut out = SyncOutcome::default();

    // 0. Tear-off drags that ended: the engine decides what the drop meant (dock / zone / tear off)
    //    and queues the surface changes + event.
    let drops: Vec<(NodeId, TearDropReport)> = lw
        .transient_windows
        .open_windows()
        .iter()
        .filter_map(|w| match &w.surface {
            OptionRefAny::Some(m) => read(m, |d| d.drop).flatten().map(|r| (w.source_node, r)),
            OptionRefAny::None => None,
        })
        .collect();
    for (node, report) in drops {
        if let Some(w) = lw
            .transient_windows
            .open_windows()
            .iter()
            .find(|w| w.source_node == node)
        {
            if let OptionRefAny::Some(m) = &w.surface {
                write(m, |d| d.drop = None);
            }
        }
        let changed = lw.drop_transient_window(node, report.origin, report.cursor);
        log_debug!(
            LogCategory::Window,
            "[transient] drop of node {:?} at {:?} (cursor {:?}): changed={}",
            node,
            report.origin,
            report.cursor,
            changed
        );
        if changed {
            // Re-place against the parent's current layout immediately after drop changes anchor/kind.
            super::layout::reconcile_transient_windows(lw, parent_state);
        }
    }

    // 0b. A close a callback in a popup asked for, the threads one started: the parent's
    //     (`post_close_owner`, `post_owner_thread`).
    for w in lw.transient_windows.open_windows() {
        if let OptionRefAny::Some(m) = &w.surface {
            if take_close_owner(m) {
                out.close_owner = true;
            }
            out.threads.extend(take_owner_threads(m));
            out.app_copy = take_app_copy(m).or(out.app_copy);
        }
    }

    // 1. Dismissals posted by popups.
    let dismissed: Vec<NodeId> = lw
        .transient_windows
        .open_windows()
        .iter()
        .filter(|w| match &w.surface {
            OptionRefAny::Some(m) => read(m, |d| d.dismissed).unwrap_or(false),
            OptionRefAny::None => false,
        })
        .map(|w| w.source_node)
        .collect();
    let mut any_dismissed = false;
    for node in dismissed {
        if let Some(closed) = lw.dismiss_transient_window(node) {
            if let OptionRefAny::Some(m) = &closed.surface {
                write(m, |d| d.closed = true);
            }
            any_dismissed = true;
            log_debug!(
                LogCategory::Window,
                "[transient] popup {:?} dismissed by the user",
                closed.content_dom
            );
        }
    }
    if any_dismissed {
        // The popup handed the keyboard back: the invoker's ring returns.
        // This runs after the pass's display list was built.
        lw.refresh_focus_ring();
    }

    // 4 (first). Handle mailboxes closed by `open=false` or node removal before the early return
    //    below, since a rebuild that removes the transient node may leave an empty open list/diff.
    for m in lw.transient_windows.take_closed_surfaces() {
        if let OptionRefAny::Some(m) = m {
            // The answer that closed the parent also dropped its question
            // (a CloseGuard's "Don't Save"): the close is still the parent's.
            if take_close_owner(&m) {
                out.close_owner = true;
            }
            // The answer that closed the popup started work (AzPhoto's
            // export sheet): it is the parent's now.
            out.threads.extend(take_owner_threads(&m));
            out.app_copy = take_app_copy(&m).or(out.app_copy);
            if write(&m, |d| d.closed = true) {
                out.wake_all = true;
            }
        }
    }

    let diff = lw.take_transient_diff();
    if diff.is_empty() && lw.transient_windows.open_windows().is_empty() {
        return out;
    }

    // 2 + 3. Open or refresh every window that is still open.
    let cursor = match parent_state.mouse_state.cursor_position {
        azul_core::window::CursorPosition::InWindow(p) => Some(p),
        _ => None,
    };
    let root = lw
        .layout_results
        .get(&DomId::ROOT_ID)
        .map(|r| r.styled_dom.clone());
    let open: Vec<OpenTransientWindow> = lw.transient_windows.open_windows().to_vec();
    // The screens are asked of the operating system when a popup first needs them, not on every pass.
    let mut screens: Option<Vec<ScreenRects>> = None;
    for w in open {
        if w.has_no_surface() {
            // Inline content of its parent / zone, or an overlay over its page (a
            // one-surface window): laid out by the parent's own pass, no surface of
            // its own. (A torn-off inline panel is a toplevel like any other,
            // created below once `torn` is set.)
            continue;
        }
        let Some(styled) = root.as_ref() else { break };
        let Some(mut content) =
            azul_core::transient::extract_subtree_as_dom(styled, w.source_node)
        else {
            continue;
        };
        // Laid out in its window as it was measured: no bigger than the
        // window, the rest scrolling.
        azul_core::transient::fit_root_to(&mut content, w.content_size);
        match &w.surface {
            OptionRefAny::None => {
                // Create popup or torn-off toplevel window, inheriting the opener's `:focus-visible` bit.
                let focus_visible = lw.focus_manager.focus_is_visible;
                let title = transient_window_title(
                    styled,
                    w.source_node,
                    parent_state.title.as_str(),
                );
                let (mut options, mailbox) = if w.torn.is_some() {
                    toplevel_create_options(
                        parent_window_id,
                        parent_state,
                        &w,
                        content,
                        &title,
                        focus_visible,
                        window,
                    )
                } else {
                    popup_create_options(
                        parent_window_id,
                        parent_state,
                        &w,
                        content,
                        cursor,
                        focus_visible,
                        window,
                        screens.get_or_insert_with(|| screens_seen_from(window)),
                    )
                };
                options.window_state.title = title.as_str().into();
                if w.torn.is_none() {
                    let titled = transient_has_titlebar(styled, w.source_node);
                    style_transient_window(
                        &mut options.window_state,
                        w.placement.anchor,
                        titled,
                        &title,
                    );
                }
                // Live inline-tear panels start mouse-transparent (`following = true`) so the
                // parent's ongoing drag is not interrupted when the proxy appears under the cursor.
                if lw.inline_tear.map(|t| t.node) == Some(w.source_node) {
                    write(&mailbox, |d| d.following = true);
                }
                // The popup's focus model, decided where the content's roles
                // are visible: a combobox's list leaves focus on the field.
                let takes_focus =
                    azul_layout::transient::transient_takes_focus(styled, w.source_node);
                write(&mailbox, |d| d.takes_focus = takes_focus);
                if let Some(slot) = lw.transient_windows.get_mut(w.content_dom) {
                    slot.surface = OptionRefAny::Some(mailbox);
                }
                if focus_trace {
                    eprintln!(
                        "[focus] transient window created: node={:?} dom={:?} size={:?} \
                         opener_ring={focus_visible}",
                        w.source_node, w.content_dom, w.content_size
                    );
                }
                log_debug!(
                    LogCategory::Window,
                    "[transient] opening {} {:?}: {}x{} at {:?}",
                    if w.torn.is_some() {
                        "toplevel"
                    } else {
                        "popup"
                    },
                    w.content_dom,
                    w.content_size.width,
                    w.content_size.height,
                    options.window_state.position
                );
                out.create.push(options);
            }
            OptionRefAny::Some(m) => {
                let moved = diff.moved.contains(&w.content_dom);
                let changed = read(m, |d| looks_different(&d.content, &content)).unwrap_or(false);
                if !moved && !changed {
                    // Same visual appearance with fresh callback payloads: update content without
                    // moving or waking the window.
                    write(m, |d| d.content = content);
                } else {
                    // A popup follows its anchor (the parent scrolled, the
                    // zone it docked onto moved); a torn toplevel is where
                    // the user put it and only its content refreshes.
                    let floating = w.placement.floating(cursor);
                    let origin = if w.torn.is_some() {
                        None
                    } else {
                        let bounds = popup_bounds(
                            screens.get_or_insert_with(|| screens_seen_from(window)),
                            parent_state.size.dimensions,
                            floating.anchor,
                        );
                        let resolved =
                            w.placement.resolve_within(w.content_size, cursor, bounds);
                        let was_at = read(m, |d| (d.origin, d.placement.anchor_rect));
                        Some(match (w.placement.anchor, was_at) {
                            (TransientAnchor::Dialog, Some(was_at)) => dialog_origin(
                                w.content_size,
                                resolved,
                                was_at,
                                w.placement.anchor_rect,
                                bounds,
                            ),
                            _ => resolved,
                        })
                    };
                    write(m, |d| {
                        d.content = content;
                        d.placement = w.placement;
                        d.floating = floating;
                        d.content_size = w.content_size;
                        if let Some(o) = origin {
                            if d.drag.is_none() {
                                d.origin = o;
                            }
                        }
                        d.generation += 1;
                    });
                    out.wake_all = true;
                }
            }
        }
    }

    if !out.is_empty() {
        log_debug!(
            LogCategory::Window,
            "[transient] sync: create={} wake_all={}",
            out.create.len(),
            out.wake_all
        );
    }
    out
}

/// Returns `true` when `new` differs structurally or visually from `old` using DOM fingerprints
/// (ignoring callback payload identity, which changes on every parent rebuild).
fn looks_different(old: &Dom, new: &Dom) -> bool {
    azul_core::dom::fingerprint_built_dom(old).0 != azul_core::dom::fingerprint_built_dom(new).0
}

/// What the popup side found in its mailbox this pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PopupAction {
    /// No transient action required.
    Nothing,
    /// The parent closed this popup: close the window.
    Close,
    /// The parent re-placed / re-measured this popup: move and resize the
    /// window to match (`origin` in parent coordinates, `None` for a torn
    /// toplevel, which stays where the user put it).
    Place {
        /// The window position, in the backend's screen units.
        position: Option<WindowPosition>,
        size: LogicalSize,
    },
}

/// The popup side: act on what the parent wrote. `placed_generation` is the
/// mailbox generation the window last applied; the returned one replaces it.
#[must_use]
pub fn poll_popup(state: &FullWindowState) -> PopupAction {
    let Some(m) = mailbox_of(state) else {
        return PopupAction::Nothing;
    };
    let Some((closed, generation, origin, placed_at, size, torn, dragging, following, scale)) =
        read(&m, |d| {
            (
                d.closed,
                d.generation,
                d.origin,
                d.placed_at,
                d.content_size,
                d.torn,
                d.drag.is_some(),
                d.following,
                d.screen_scale,
            )
        })
    else {
        return PopupAction::Nothing;
    };
    if closed {
        return PopupAction::Close;
    }
    // The window's own state is the "last applied" record: a placement the
    // parent wrote shows up as a position/size that differs from it.
    let _ = generation;
    if dragging {
        return PopupAction::Nothing;
    }
    // Live drag proxy tracks the parent's cursor via `origin` every frame while torn.
    if following {
        let position = relative_position(origin, scale);
        if state.position != position {
            return PopupAction::Place {
                position: Some(position),
                size,
            };
        }
        return PopupAction::Nothing;
    }
    let size_differs = state.size.dimensions != size;
    let (want_pos, pos_differs) = if state.flags.window_type == WindowType::Dialog {
        // A dialog's window is the system's to manage: it reports its place in screen coordinates,
        // so a new place is one the parent wrote since. With a title bar it stays where the user
        // moved it, and only its size follows the content.
        let pos_differs = is_attached_dialog(state) && placed_at != origin;
        let place = is_attached_dialog(state) && (pos_differs || size_differs);
        (place.then(|| relative_position(origin, scale)), pos_differs)
    } else {
        let want_pos = (!torn).then(|| relative_position(origin, scale));
        (want_pos, want_pos.is_some_and(|p| state.position != p))
    };
    if pos_differs || size_differs {
        PopupAction::Place {
            position: want_pos,
            size,
        }
    } else {
        PopupAction::Nothing
    }
}

/// The proxy window's mailbox for the inline-tear `node`, if it has a surface
/// yet (it is created a pass after the tear began). The parent talks to the
/// child through this.
#[must_use]
pub fn inline_tear_mailbox(lw: &LayoutWindow, node: NodeId) -> Option<RefAny> {
    lw.transient_windows
        .open_windows()
        .iter()
        .find(|w| w.source_node == node)
        .and_then(|w| match &w.surface {
            OptionRefAny::Some(m) => Some(m.clone()),
            OptionRefAny::None => None,
        })
}

/// Returns `true` if this window is a parent-driven live drag proxy.
///
/// Following proxies must be mouse-transparent so pointer events pass through to the parent's
/// ongoing drag and drop-zone hit-test; restored to interactive once dropped.
#[must_use]
pub fn proxy_is_following(state: &FullWindowState) -> bool {
    mailbox_of(state)
        .and_then(|m| read(&m, |d| d.following))
        .unwrap_or(false)
}

/// Parent -> proxy: moves a live inline-tear proxy to `origin` (parent logical coordinates) and
/// sets `following` so the window honors `origin` while torn. Returns `false` if not a mailbox.
pub fn drive_proxy(mailbox: &RefAny, origin: LogicalPosition) -> bool {
    write(mailbox, |d| {
        d.origin = origin;
        d.following = true;
    })
}

/// The inline-tear drag ended: stop driving the proxy. Whatever the drop
/// decided (docked back inline, re-docked onto a zone, or left floating), the
/// parent is no longer moving it.
pub fn release_proxy(mailbox: &RefAny) -> bool {
    write(mailbox, |d| d.following = false)
}

/// Converts `origin` (parent logical px) into a `RelativeToParentWindow` `WindowPosition` using
/// `screen_scale` (parent DPI scale on Windows/X11, 1.0 elsewhere).
#[must_use]
pub fn relative_position(origin: LogicalPosition, screen_scale: f32) -> WindowPosition {
    let window = WindowToScreen::new(ScreenPoint::new(0.0, 0.0), screen_scale);
    WindowPosition::RelativeToParentWindow(window.offset_from_content(window.point(origin)))
}

/// Is a tear-off drag running in this window?
#[must_use]
pub fn tear_drag_active(state: &FullWindowState) -> bool {
    mailbox_of(state).is_some_and(|m| read(&m, |d| d.drag.is_some()).unwrap_or(false))
}

/// Popup side (`DragStart` over `-azul-app-region: drag`): starts a tear-off drag if allowed,
/// using `press` (where the button went down) as the local anchor; returns `false` if disallowed.
pub fn tear_drag_begin(state: &FullWindowState, press: Option<LogicalPosition>) -> bool {
    let Some(m) = mailbox_of(state) else {
        return false;
    };
    let Some(allowed) = read(&m, |d| d.placement.tearoff != TransientTearoff::None) else {
        return false;
    };
    if !allowed {
        return false;
    }
    let Some(cursor) = press.or_else(|| state.mouse_state.cursor_position.get_position()) else {
        return false;
    };
    write(&m, |d| {
        d.drag = Some(TearDrag {
            press_local: cursor,
            origin_at_press: d.origin,
        });
    })
}

/// Popup side (`Drag` while tearing): updates mailbox `origin` and returns the new
/// `WindowPosition`, or `None` if idle or unmoved.
///
/// When `window_follows` is `true` (macOS, Windows, X11), cursor delta is residual since the last
/// move and advances `origin`; when `false` (`xdg_wm_base` v1 without `xdg_popup.reposition`),
/// delta is cumulative from `origin_at_press`.
#[must_use]
pub fn tear_drag_move(state: &FullWindowState, window_follows: bool) -> Option<WindowPosition> {
    let m = mailbox_of(state)?;
    let (drag, origin, torn, screen_scale) =
        read(&m, |d| (d.drag, d.origin, d.torn, d.screen_scale))?;
    let drag = drag?;
    let cursor = state.mouse_state.cursor_position.get_position()?;
    let dx = cursor.x - drag.press_local.x;
    let dy = cursor.y - drag.press_local.y;
    if dx.abs() < 0.5 && dy.abs() < 0.5 {
        return None;
    }
    let new_origin = if window_follows {
        LogicalPosition::new(origin.x + dx, origin.y + dy)
    } else {
        LogicalPosition::new(drag.origin_at_press.x + dx, drag.origin_at_press.y + dy)
    };
    write(&m, |d| d.origin = new_origin);
    // The pointer moved in logical px; the window is moved in screen units.
    let (dx_screen, dy_screen) = (dx * screen_scale, dy * screen_scale);
    #[allow(clippy::cast_possible_truncation)] // whole pixels
    let position = if torn {
        match state.position {
            WindowPosition::Initialized(p) => WindowPosition::Initialized(PhysicalPosition::new(
                p.x + dx_screen.round() as i32,
                p.y + dy_screen.round() as i32,
            )),
            // No screen coordinates (Wayland): a torn toplevel cannot be
            // moved by its content; the compositor's own move does that.
            other => other,
        }
    } else {
        relative_position(new_origin, screen_scale)
    };
    Some(position)
}

/// Popup side (`DragEnd`): posts final window origin and pointer coordinates (in parent space) to
/// the mailbox, using the moved origin when `window_follows` is `true` or `origin_at_press` when
/// `false`. Returns `true` if a report was posted.
pub fn tear_drag_end(state: &FullWindowState, window_follows: bool) -> bool {
    let Some(m) = mailbox_of(state) else {
        return false;
    };
    let Some((drag, origin)) = read(&m, |d| (d.drag, d.origin)) else {
        return false;
    };
    let Some(drag) = drag else {
        return false;
    };
    let local = state
        .mouse_state
        .cursor_position
        .get_position()
        .unwrap_or(LogicalPosition::zero());
    let actual = if window_follows {
        origin
    } else {
        drag.origin_at_press
    };
    let cursor = LogicalPosition::new(actual.x + local.x, actual.y + local.y);
    write(&m, |d| {
        d.drag = None;
        d.drop = Some(TearDropReport { origin, cursor });
    })
}

/// Why a popup dismissed itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DismissCause {
    /// Escape was pressed in the popup.
    Escape,
    /// The popup lost window focus (the user went somewhere else).
    FocusLost,
}

/// Popup side: returns the [`DismissCause`] for this input transition, if any.
///
/// Escape dismisses `outside` and `escape`; focus loss dismisses `outside` and `outside-only`
/// (which handles Escape internally); `none` never auto-dismisses. When `pick_in_flight` is `true`
/// (screen color picker active), popups stay open across focus loss to receive the sampled color.
#[must_use]
pub fn popup_dismiss_cause(
    previous: &FullWindowState,
    current: &FullWindowState,
    pick_in_flight: bool,
) -> Option<DismissCause> {
    // Window-based fallback menus (Menu type without a mailbox) light-dismiss identically.
    let policy = match mailbox_of(current) {
        Some(m) => {
            let (torn, dismiss) = read(&m, |d| (d.torn, d.placement.dismiss))?;
            if torn {
                // Torn-off palettes are frameless (no close button), so keep Escape dismissal while
                // disabling focus-loss dismissal so users can work alongside the document.
                TransientDismiss::Escape
            } else {
                dismiss
            }
        }
        None if current.flags.window_type == WindowType::Menu => TransientDismiss::Outside,
        None => return None,
    };
    if policy == TransientDismiss::None {
        return None;
    }
    // The eyedropper's loupe window (or the system sampler) takes the
    // focus; the popup that asked must survive that to hear the answer.
    if pick_in_flight {
        return None;
    }
    // `outside-only`: the content answers Escape (a dialog's cancelable
    // `cancel` step), so the engine must not spend the key first.
    if fresh_escape(previous, current) && policy != TransientDismiss::OutsideOnly {
        return Some(DismissCause::Escape);
    }
    if matches!(
        policy,
        TransientDismiss::Outside | TransientDismiss::OutsideOnly
    ) && previous.window_focused
        && !current.window_focused
    {
        return Some(DismissCause::FocusLost);
    }
    None
}

/// The popup side: post `dismissed` to the parent. The caller closes the
/// window and wakes all windows.
pub fn post_dismissed(state: &FullWindowState) -> bool {
    mailbox_of(state).is_some_and(|m| {
        // Parent already closed this popup; skip reporting dismissal.
        if read(&m, |d| d.closed).unwrap_or(true) {
            return false;
        }
        write(&m, |d| d.dismissed = true)
    })
}

/// Popup side: forwards `CallbackInfo::close_window` to the owning parent via
/// [`SyncOutcome::close_owner`]; returns `false` for non-popups (which close themselves).
pub fn post_close_owner(state: &FullWindowState) -> bool {
    mailbox_of(state).is_some_and(|m| {
        // A torn-off toplevel is a window of its own (it closes itself and
        // reports `dismissed`); a popup the parent already closed has no
        // owner to ask.
        if read(&m, |d| d.torn || d.closed).unwrap_or(true) {
            return false;
        }
        write(&m, |d| d.close_owner = true)
    })
}

/// The parent side: the close a popup posted ([`post_close_owner`]), taken
/// once.
fn take_close_owner(mailbox: &RefAny) -> bool {
    let mut asked = false;
    write(mailbox, |d| asked = core::mem::take(&mut d.close_owner));
    asked
}

/// Popup side: transfers `CallbackInfo::add_thread` threads to the owning parent via
/// [`SyncOutcome::threads`] so background work outlives popup closure; returns `false` for
/// non-popups.
pub fn post_owner_thread(state: &FullWindowState, thread_id: ThreadId, thread: Thread) -> bool {
    mailbox_of(state).is_some_and(|m| {
        // A torn-off toplevel is a window of its own; a popup the parent
        // already closed has no owner left to take it.
        if read(&m, |d| d.torn || d.closed).unwrap_or(true) {
            return false;
        }
        write(&m, |d| d.owner_threads.push((thread_id, thread)))
    })
}

/// The parent side: the threads a popup posted ([`post_owner_thread`]).
fn take_owner_threads(mailbox: &RefAny) -> Vec<(ThreadId, Thread)> {
    let mut taken = Vec::new();
    write(mailbox, |d| taken = core::mem::take(&mut d.owner_threads));
    taken
}

/// Popup side: hands where a copy of this popup's callbacks stands to the owning parent via [`SyncOutcome::app_copy`], whose
/// callbacks hear the answer also when the popup is closed by then. Returns `false` for non-popups.
pub fn post_app_copy(state: &FullWindowState, copy: &AppCopy) -> bool {
    mailbox_of(state).is_some_and(|m| {
        // Also from a torn-off window: its page is still a part of the parent's, and the app listens at the page of the
        // parent. The parent has closed it: no pass of the parent reads the mailbox any more.
        if read(&m, |d| d.closed).unwrap_or(true) {
            return false;
        }
        write(&m, |d| d.app_copy = Some(copy.clone()))
    })
}

/// The parent side: the copy a popup posted ([`post_app_copy`]), taken once.
fn take_app_copy(mailbox: &RefAny) -> Option<AppCopy> {
    let mut taken = None;
    write(mailbox, |d| taken = d.app_copy.take());
    taken
}

/// Popup side: the frame this popup just painted, for the screenshot of the window it hangs from.
/// It is `width` x `height` device pixels, premultiplied RGBA. On a desktop a popup is a window of its
/// own, and the frame of its parent does not hold it ([`azul_layout::transient_surface`]). Nothing is
/// published by a window that is no popup, or by a frame that is empty or over the cap of a surface.
pub fn publish_frame(state: &FullWindowState, width: u32, height: u32, rgba: Arc<Vec<u8>>) {
    let Some(mailbox) = mailbox_of(state) else {
        return;
    };
    let mut refused = false;
    write(&mailbox, |d| {
        d.frame = SurfacePicture::new(d.content_dom, LogicalPosition::zero(), width, height, rgba);
        refused = d.frame.is_none();
    });
    if refused {
        log_warn!(
            LogCategory::Rendering,
            "[transient] a popup frame of {}x{} pixels is not published: a surface is at most {} pixels on a side",
            width,
            height,
            azul_layout::transient_surface::MAX_SURFACE_SIDE
        );
    }
}

/// Popup side: the pictures of the windows this popup holds open, for the screenshot of the window it
/// hangs from. An example is a list that hangs off a sheet. They stand in the coordinates of the popup.
pub fn publish_nested(state: &FullWindowState, nested: &[SurfacePicture]) {
    if let Some(mailbox) = mailbox_of(state) {
        write(&mailbox, |d| d.nested = nested.to_vec());
    }
}

/// Parent side: the pictures of the surfaces of the windows `lw` holds open, as their popups
/// published them. They are in the order the app opened the windows. The frame of a popup comes
/// first, then the windows it holds open. They stand in the coordinates of `lw`. The screenshot of the
/// window paints them over its page ([`azul_layout::callbacks::CallbackInfo::render_screenshot`]).
pub fn collect_pictures(lw: &mut LayoutWindow) {
    let mut pictures = Vec::new();
    for w in lw.transient_windows.open_windows() {
        let OptionRefAny::Some(mailbox) = &w.surface else {
            continue;
        };
        let Some((frame, nested, origin)) =
            read(mailbox, |d| (d.frame.clone(), d.nested.clone(), d.origin))
        else {
            continue;
        };
        pictures.extend(
            frame
                .iter()
                .chain(nested.iter())
                .map(|picture| picture.handed_up(w.content_dom, origin)),
        );
    }
    lw.transient_windows.set_surface_pictures(pictures);
}

/// Popup side: whether something in this popup still moves, for a script that waits until the window it
/// hangs from has settled. Written only when it changes.
pub fn publish_motion(state: &FullWindowState, moves: bool) {
    if let Some(mailbox) = mailbox_of(state) {
        if read(&mailbox, |d| d.moves != moves).unwrap_or(false) {
            write(&mailbox, |d| d.moves = moves);
        }
    }
}

/// Parent side: whether a window `lw` holds open still moves, as the popups said last ([`publish_motion`]).
pub fn collect_motion(lw: &mut LayoutWindow) {
    let moves = lw.transient_windows.open_windows().iter().any(|w| match &w.surface {
        OptionRefAny::Some(mailbox) => read(mailbox, |d| d.moves).unwrap_or(false),
        OptionRefAny::None => false,
    });
    lw.transient_windows.set_surfaces_move(moves);
}

/// Popup side: notifies the parent when a popup or torn toplevel closes independently (e.g. close
/// button or app request) so `Dismissed` fires; no-op if already closed by the parent.
pub fn post_dismissed_on_close(previous: &FullWindowState, current: &FullWindowState) -> bool {
    if previous.flags.close_requested || !current.flags.close_requested {
        return false;
    }
    post_dismissed(current)
}

/// Any mouse button held in `state`.
fn a_button_is_down(state: &FullWindowState) -> bool {
    state.mouse_state.left_down || state.mouse_state.right_down || state.mouse_state.middle_down
}

/// A fresh mouse press: no button was down, one is now.
#[must_use]
pub fn fresh_press(previous: &FullWindowState, current: &FullWindowState) -> bool {
    a_button_is_down(current) && !a_button_is_down(previous)
}

/// The press is over: a button was down, none is now.
#[must_use]
pub fn fresh_release(previous: &FullWindowState, current: &FullWindowState) -> bool {
    a_button_is_down(previous) && !a_button_is_down(current)
}

/// A fresh Escape press: Escape was not held, it is now.
#[must_use]
pub fn fresh_escape(previous: &FullWindowState, current: &FullWindowState) -> bool {
    let esc = |s: &FullWindowState| {
        s.keyboard_state
            .pressed_virtual_keycodes
            .as_ref()
            .contains(&VirtualKeyCode::Escape)
    };
    esc(current) && !esc(previous)
}

/// Parent side: closes popups permitting Escape when the parent receives Escape while open;
/// returns `true` if any popup was closed.
pub fn dismiss_on_escape(
    previous: &FullWindowState,
    current: &FullWindowState,
    lw: &mut LayoutWindow,
) -> bool {
    if !fresh_escape(previous, current) {
        return false;
    }
    let targets: Vec<NodeId> = lw
        .transient_windows
        .open_windows()
        .iter()
        .filter(|w| !w.has_no_surface() && w.torn.is_none())
        // `none` never closes, and `outside-only` leaves Escape to the
        // content (the forwarded key reaches its handler instead).
        .filter(|w| {
            matches!(
                w.placement.dismiss,
                TransientDismiss::Outside | TransientDismiss::Escape
            )
        })
        .map(|w| w.source_node)
        .collect();
    let mut any = false;
    for node in targets {
        if let Some(closed) = lw.dismiss_transient_window(node) {
            if let OptionRefAny::Some(m) = &closed.surface {
                write(m, |d| d.closed = true);
            }
            any = true;
        }
    }
    any
}

/// Parent side: closes all open popups ([`TransientWindowManager::close_all`]) and marks their
/// mailboxes closed when the parent window closes (ensuring nested popups hoisted into root
/// registries are closed even without a final layout pass). Returns `true` if any mailbox changed.
///
/// [`TransientWindowManager::close_all`]: azul_layout::transient::TransientWindowManager::close_all
pub fn close_parent(lw: &mut LayoutWindow) -> bool {
    let _ = lw.transient_windows.close_all();
    let mut told = false;
    for surface in lw.transient_windows.take_closed_surfaces() {
        if let OptionRefAny::Some(m) = surface {
            told |= write(&m, |d| d.closed = true);
        }
    }
    told
}

/// Parent side: dismisses `dismiss=outside` popups when a fresh mouse press lands in the parent
/// window; returns `true` if any popup was dismissed.
pub fn dismiss_outside_on_press(
    previous: &FullWindowState,
    current: &FullWindowState,
    lw: &mut LayoutWindow,
) -> bool {
    if !fresh_press(previous, current) {
        return false;
    }
    // Exempt presses on the popup's own anchor/invoker so its click handler handles toggling
    // without light-dismiss racing with release and reopening it.
    let press_at = match current.mouse_state.cursor_position {
        azul_core::window::CursorPosition::InWindow(p) => Some(p),
        _ => None,
    };
    let on_anchor = |w: &OpenTransientWindow| {
        press_at.is_some_and(|p| {
            let a = w.placement.anchor_rect;
            p.x >= a.origin.x
                && p.x <= a.origin.x + a.size.width
                && p.y >= a.origin.y
                && p.y <= a.origin.y + a.size.height
        })
    };
    let targets: Vec<NodeId> = lw
        .transient_windows
        .open_windows()
        .iter()
        // Light-dismiss applies only to popups with a surface of their own (not inline panels, overlays shown
        // inside the window, or torn palettes).
        .filter(|w| !w.has_no_surface() && w.torn.is_none())
        .filter(|w| {
            matches!(
                w.placement.dismiss,
                TransientDismiss::Outside | TransientDismiss::OutsideOnly
            ) && !on_anchor(w)
        })
        .map(|w| w.source_node)
        .collect();
    let mut any = false;
    for node in targets {
        if let Some(closed) = lw.dismiss_transient_window(node) {
            if let OptionRefAny::Some(m) = &closed.surface {
                write(m, |d| d.closed = true);
            }
            any = true;
        }
    }
    any
}

/// The parent side of a window with ONE surface: a fresh press while overlays (popups shown
/// inside this window) are open closes those it is outside of
/// ([`LayoutWindow::dismiss_overlays_on_press`]). The press is not spent.
pub fn dismiss_overlays_on_press(
    previous: &FullWindowState,
    current: &FullWindowState,
    lw: &mut LayoutWindow,
) -> bool {
    if !fresh_press(previous, current) {
        return false;
    }
    let press_at = match current.mouse_state.cursor_position {
        azul_core::window::CursorPosition::InWindow(p) => Some(p),
        _ => None,
    };
    lw.dismiss_overlays_on_press(press_at)
}

/// The parent side of a window with ONE surface: a fresh Escape closes the top overlay whose policy
/// leaves it to the engine ([`LayoutWindow::dismiss_top_overlay_on_escape`]).
pub fn dismiss_overlay_on_escape(
    previous: &FullWindowState,
    current: &FullWindowState,
    lw: &mut LayoutWindow,
) -> bool {
    fresh_escape(previous, current) && lw.dismiss_top_overlay_on_escape()
}

/// Parent side: dismisses light-dismiss list popups (which leave focus on their invoker and have
/// no active window focus loss of their own) when the parent deactivates. Focus-taking popups are
/// left open since the parent deactivates in their favor. Returns `true` if any popup closed.
pub fn dismiss_list_popups_on_deactivation(
    previous: &FullWindowState,
    current: &FullWindowState,
    lw: &mut LayoutWindow,
) -> bool {
    if !(previous.is_window_active() && !current.is_window_active()) {
        return false;
    }
    let targets: Vec<NodeId> = {
        let Some(root) = lw
            .layout_results
            .get(&DomId::ROOT_ID)
            .map(|r| &r.styled_dom)
        else {
            return false;
        };
        lw.transient_windows
            .open_windows()
            .iter()
            .filter(|w| !w.has_no_surface() && w.torn.is_none())
            .filter(|w| {
                matches!(
                    w.placement.dismiss,
                    TransientDismiss::Outside | TransientDismiss::OutsideOnly
                )
            })
            .filter(|w| !azul_layout::transient::transient_takes_focus(root, w.source_node))
            .map(|w| w.source_node)
            .collect()
    };
    let mut any = false;
    for node in targets {
        if let Some(closed) = lw.dismiss_transient_window(node) {
            if let OptionRefAny::Some(m) = &closed.surface {
                write(m, |d| d.closed = true);
            }
            any = true;
        }
    }
    any
}

/// Target surface for a Wayland `wl_keyboard.enter` / `leave` event shared by parent and `xdg_popup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardFocusSurface {
    /// The window's own surface: the window itself was (de)activated.
    Parent,
    /// The window's open popup: the popup took (or gave up) the keyboard.
    Popup,
    /// Neither (a destroyed surface arrives as null): treated as the parent.
    Other,
}

/// Routes a Wayland keyboard enter/leave event by `wl_surface` (`parent` vs. `popup`).
///
/// Keeps the parent inactive while an open popup holds keyboard focus (matching macOS/Win32
/// behavior for focus rings and `:backdrop`) rather than flickering on popup focus transfer.
#[must_use]
pub fn keyboard_focus_surface(
    surface: usize,
    parent: usize,
    popup: Option<usize>,
) -> KeyboardFocusSurface {
    if surface == 0 {
        KeyboardFocusSurface::Other
    } else if popup == Some(surface) {
        KeyboardFocusSurface::Popup
    } else if surface == parent {
        KeyboardFocusSurface::Parent
    } else {
        KeyboardFocusSurface::Other
    }
}

/// Serial for `xdg_popup.grab`: prefers `last_input_serial` (latest key, button press or finger) over
/// `pointer_serial` (which may be a pointer-enter serial rejected by strict compositors like Mutter).
#[must_use]
pub const fn popup_grab_serial(last_input_serial: u32, pointer_serial: u32) -> u32 {
    if last_input_serial != 0 {
        last_input_serial
    } else {
        pointer_serial
    }
}

#[cfg(test)]
mod tests {
    use azul_core::{geom::LogicalRect, transient::TransientAnchor};
    use azul_layout::transient::placement_for;

    use super::*;

    fn open_window(dom: usize) -> OpenTransientWindow {
        let cfg = azul_core::transient::TransientWindowConfig::opened();
        OpenTransientWindow {
            source_node: NodeId::new(3),
            content_dom: azul_layout::transient::transient_dom_id(dom),
            placement: placement_for(
                NodeId::new(3),
                LogicalRect::new(
                    LogicalPosition::new(48.0, 48.0),
                    LogicalSize::new(60.0, 24.0),
                ),
                &cfg,
            ),
            content_size: LogicalSize::new(240.0, 160.0),
            surface: OptionRefAny::None,
            torn: None,
            anchor_override: None,
            attr_torn: false,
            overlay: None,
        }
    }

    /// Popups and dialogs inherit their parent's light/dark mode and background rather than the
    /// desktop's mode, preventing a white flash on dark windows before the first frame.
    #[test]
    fn a_dialog_opened_from_a_dark_window_starts_on_the_dark_background() {
        use azul_core::window::{DarkLightMode, OptionDarkLightMode};
        let mut parent = FullWindowState::default();
        parent.mode = DarkLightMode::Dark;
        // SystemStyle implements Drop, so it is built and then set, not
        // filled in from a default with `..`.
        let mut light_desktop = azul_css::system::SystemStyle::default();
        light_desktop.mode = azul_css::system::DarkLightMode::Light;
        let w = open_window(0);
        let (mut opts, _mailbox) =
            popup_create_options(0xABCD, &parent, &w, Dom::create_div(), None, false, None, &[]);
        as_dialog_window(&mut opts.window_state, "Save changes?");
        assert_eq!(opts.mode, OptionDarkLightMode::Some(DarkLightMode::Dark));
        // The app does not pin a mode: the dialog follows its parent's.
        super::super::resolve_initial_background_color(
            &mut opts,
            &light_desktop,
            OptionDarkLightMode::None,
        );
        let dark = super::super::mode_background(
            DarkLightMode::Dark,
            &light_desktop,
            azul_css::props::basic::OptionColorU::None,
            azul_css::props::basic::OptionColorU::None,
        );
        assert_eq!(
            opts.window_state.background_color.into_option(),
            Some(dark),
            "the window is cleared to the dark background before its first frame"
        );
    }

    /// A dialog window is titled by its dialog (the `<transient-window>`
    /// node's `title` or `aria-label`), else by the window that opened it -
    /// the app's own title - and never by a made-up word ("Panel", "Popup").
    #[test]
    fn a_dialog_window_is_titled_by_its_dialog_or_else_by_its_parent_window() {
        use azul_core::{dom::AttributeType, styled_dom::StyledDom};
        let window = |label: Option<&str>| {
            let mut node = Dom::create_node(azul_core::dom::NodeType::TransientWindow(
                azul_core::transient::TransientWindowConfig::opened(),
            ));
            if let Some(l) = label {
                node = node.with_attribute(AttributeType::AriaLabel(l.into()));
            }
            StyledDom::create_from_dom(Dom::create_body().with_child(node))
        };
        let titled = window(Some("Save changes"));
        assert_eq!(
            transient_window_title(&titled, NodeId::new(1), "AzNotes"),
            "Save changes"
        );
        let untitled = window(None);
        assert_eq!(
            transient_window_title(&untitled, NodeId::new(1), "AzNotes"),
            "AzNotes",
            "an untitled dialog takes its parent window's title"
        );
    }

    /// Whether a transient window has the system's title bar is its node's
    /// `titlebar` attribute: neither a popover nor a dialog has one unless it
    /// asks.
    #[test]
    fn a_transient_windows_title_bar_is_its_nodes_choice() {
        use azul_core::{dom::AttributeType, styled_dom::StyledDom};
        let page = |titlebar: Option<bool>| {
            let mut node = Dom::create_node(azul_core::dom::NodeType::TransientWindow(
                azul_core::transient::TransientWindowConfig::opened(),
            ));
            if let Some(t) = titlebar {
                node = node.with_attribute(AttributeType::Titlebar(t));
            }
            StyledDom::create_from_dom(Dom::create_body().with_child(node))
        };
        let decorations = |anchor: TransientAnchor, titlebar: Option<bool>| {
            let styled = page(titlebar);
            let titled = transient_has_titlebar(&styled, NodeId::new(1));
            let mut st = popup_window_state("AzDrive", "azul-transient", LogicalSize::new(200.0, 100.0), relative_position(LogicalPosition::zero(), 1.0));
            style_transient_window(&mut st, anchor, titled, "Add drive");
            st.flags.decorations
        };
        assert_eq!(decorations(TransientAnchor::Bottom, None), WindowDecorations::None, "a popover has no title bar");
        for asked in [None, Some(false)] {
            assert_eq!(decorations(TransientAnchor::Dialog, asked), WindowDecorations::None, "a dialog neither");
        }
        assert_eq!(
            decorations(TransientAnchor::Dialog, Some(true)),
            WindowDecorations::Normal,
            "titlebar=\"true\" gives a dialog one"
        );
        assert_eq!(
            decorations(TransientAnchor::Bottom, Some(true)),
            WindowDecorations::Normal,
            "titlebar=\"true\" gives a popover one"
        );
    }

    /// The window of a dialog, as [`sync_parent`] makes it: `titlebar` is the node's attribute.
    fn dialog_window(titlebar: bool) -> (FullWindowState, RefAny) {
        let mut w = open_window(0);
        w.placement.anchor = TransientAnchor::Dialog;
        w.placement.anchor_rect =
            LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(800.0, 600.0));
        w.placement.material = WindowBackgroundMaterial::Transparent;
        let (mut opts, mailbox) = popup_create_options(
            1,
            &FullWindowState::default(),
            &w,
            Dom::create_div(),
            None,
            false,
            None,
            &[],
        );
        style_transient_window(&mut opts.window_state, w.placement.anchor, titlebar, "Add server");
        (opts.window_state, mailbox)
    }

    /// A dialog hangs on its parent: a borderless window of the dialog kind that keeps the round
    /// corners of its content, whose place is always the one over the parent - also after the system
    /// reported it in screen coordinates.
    #[test]
    fn a_dialog_hangs_on_its_parent() {
        let (mut window, _mailbox) = dialog_window(false);
        assert_eq!(window.flags.window_type, WindowType::Dialog);
        assert_eq!(window.flags.background_material, WindowBackgroundMaterial::Transparent);
        assert!(!window.flags.is_always_on_top, "above its parent, not above other apps");
        // 240 x 160 in the middle of 800 x 600
        let over_the_parent =
            WindowPosition::RelativeToParentWindow(PhysicalPosition::new(280, 220));
        assert_eq!(window.position, over_the_parent);
        window.position = WindowPosition::Initialized(PhysicalPosition::new(1280, 720));
        assert_eq!(attached_dialog_position(&window), Some(over_the_parent));
        assert_eq!(
            poll_popup(&window),
            PopupAction::Nothing,
            "the system's word for the place it was put at is no reason to put it there again"
        );

        let (titled, _mailbox) = dialog_window(true);
        assert_eq!(attached_dialog_position(&titled), None, "the user moves it by its title bar");
        assert_eq!(titled.flags.background_material, WindowBackgroundMaterial::Opaque);
    }

    /// When the parent writes another place the dialog goes there, once.
    #[test]
    fn a_dialog_follows_the_place_its_parent_writes() {
        let (mut window, mailbox) = dialog_window(false);
        window.position = WindowPosition::Initialized(PhysicalPosition::new(1280, 720));
        write(&mailbox, |d| d.origin = LogicalPosition::new(280.0, 100.0));
        assert_eq!(
            poll_popup(&window),
            PopupAction::Place {
                position: Some(WindowPosition::RelativeToParentWindow(PhysicalPosition::new(280, 100))),
                size: LogicalSize::new(240.0, 160.0),
            }
        );
        mark_placed(&window);
        assert_eq!(poll_popup(&window), PopupAction::Nothing);
    }

    /// Content that grows leaves the top edge of a dialog where it is, until its bottom would leave the
    /// screen; a parent that changed gets its dialog in the middle again.
    #[test]
    fn a_dialog_that_grows_keeps_its_top_edge_and_stays_on_the_screen() {
        let parent = LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(1280.0, 700.0));
        let screen = LogicalRect::new(LogicalPosition::new(0.0, -50.0), LogicalSize::new(1280.0, 800.0));
        let was = (LogicalPosition::new(400.0, 250.0), parent);
        let origin = |height: f32, parent: LogicalRect| {
            let middle = LogicalPosition::new(390.0, (700.0 - height) / 2.0);
            dialog_origin(LogicalSize::new(500.0, height), middle, was, parent, screen)
        };
        assert_eq!(origin(400.0, parent), LogicalPosition::new(390.0, 250.0), "room below: the top stays");
        assert_eq!(origin(600.0, parent), LogicalPosition::new(390.0, 142.0), "up, as far as it has to");
        assert_eq!(origin(784.0, parent), LogicalPosition::new(390.0, -42.0), "as high as the screen");
        let wider = LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(1300.0, 700.0));
        assert_eq!(origin(400.0, wider), LogicalPosition::new(390.0, 150.0), "the middle of the new parent");
    }

    /// The popup window is a Menu-type, borderless, always-on-top child of
    /// the parent, exactly the engine's size, anchored below the swatch.
    #[test]
    fn the_popup_window_is_a_sized_parent_relative_menu_window() {
        let parent = FullWindowState::default();
        let w = open_window(0);
        let (opts, mailbox) =
            popup_create_options(0xABCD, &parent, &w, Dom::create_div(), None, false, None, &[]);
        assert_eq!(opts.parent_window_id, 0xABCD);
        assert!(
            !opts.size_to_content,
            "the engine measured it; no resize dance"
        );
        let st = &opts.window_state;
        assert_eq!(st.flags.window_type, WindowType::Menu);
        assert_eq!(st.flags.decorations, WindowDecorations::None);
        assert!(st.flags.is_always_on_top && !st.flags.is_resizable);
        assert_eq!(st.size.dimensions, LogicalSize::new(240.0, 160.0));
        // Bottom edge of the anchor (48+24=72), left-aligned with it.
        assert_eq!(
            st.position,
            WindowPosition::RelativeToParentWindow(PhysicalPosition::new(48, 72))
        );
        assert_eq!(w.placement.anchor, TransientAnchor::Bottom);
        assert!(mailbox_of(st).is_some(), "the ctx IS the mailbox");
        assert_eq!(read(&mailbox, |d| d.generation), Some(0));
    }

    /// List popups leave key-window focus on their invoker across all backends (including macOS
    /// and Win32) so typing keeps editing the field while navigation keys forward via mailbox.
    #[test]
    fn a_list_popup_gets_its_navigation_keys_through_the_parent_on_every_backend() {
        use azul_core::window::VirtualKeyCode::{Down, Return, A};

        for native in [false, true] {
            for key in [Down, Return] {
                assert_eq!(
                    parent_key_route(false, true, native, Some(key)),
                    ParentKeyRoute::ListPopup,
                    "{key:?} belongs to the open list, native={native}"
                );
            }
            assert_eq!(
                parent_key_route(false, true, native, Some(A)),
                ParentKeyRoute::Parent,
                "text keeps editing the field, native={native}"
            );
        }
        // Focus-taking popup: forwarded on backends without native popup focus (X11), parent-local otherwise.
        assert_eq!(
            parent_key_route(true, false, false, Some(A)),
            ParentKeyRoute::KeyboardOwner
        );
        assert_eq!(
            parent_key_route(true, false, true, Some(A)),
            ParentKeyRoute::Parent
        );
        assert_eq!(
            parent_key_route(false, false, false, Some(Down)),
            ParentKeyRoute::Parent
        );
    }

    /// Escape dismisses under `outside` and `escape`; focus loss only under `outside`; `none`
    /// never auto-dismisses.
    #[test]
    fn dismiss_causes_follow_the_policy() {
        let mk = |dismiss: TransientDismiss| {
            let mut w = open_window(0);
            w.placement.dismiss = dismiss;
            let (opts, _) = popup_create_options(
                1,
                &FullWindowState::default(),
                &w,
                Dom::create_div(),
                None,
                false,
                None,
                &[],
            );
            opts.window_state
        };
        let press_escape = |s: &mut FullWindowState| {
            s.keyboard_state.pressed_virtual_keycodes = alloc::vec![VirtualKeyCode::Escape].into();
        };

        for policy in [TransientDismiss::Outside, TransientDismiss::Escape] {
            let before = mk(policy);
            let mut after = mk(policy);
            press_escape(&mut after);
            assert_eq!(
                popup_dismiss_cause(&before, &after, false),
                Some(DismissCause::Escape),
                "{policy:?}"
            );
            // Held Escape is not a new press.
            let mut held = mk(policy);
            press_escape(&mut held);
            assert_eq!(
                popup_dismiss_cause(&held, &after, false),
                None,
                "{policy:?} held"
            );
        }

        let mut focused = mk(TransientDismiss::Outside);
        focused.window_focused = true;
        let mut unfocused = mk(TransientDismiss::Outside);
        unfocused.window_focused = false;
        assert_eq!(
            popup_dismiss_cause(&focused, &unfocused, false),
            Some(DismissCause::FocusLost)
        );
        assert_eq!(
            popup_dismiss_cause(&unfocused, &unfocused, false),
            None,
            "never focused: no edge"
        );
        assert_eq!(
            popup_dismiss_cause(&focused, &unfocused, true),
            None,
            "a pick in flight takes the focus: the popup stays to hear the answer"
        );

        let mut f2 = mk(TransientDismiss::Escape);
        f2.window_focused = true;
        let mut u2 = mk(TransientDismiss::Escape);
        u2.window_focused = false;
        assert_eq!(
            popup_dismiss_cause(&f2, &u2, false),
            None,
            "escape-only ignores focus"
        );

        let before = mk(TransientDismiss::None);
        let mut after = mk(TransientDismiss::None);
        press_escape(&mut after);
        assert_eq!(
            popup_dismiss_cause(&before, &after, false),
            None,
            "none never dismisses"
        );
    }

    /// Wayland `wl_keyboard` enter/leave events on the popup surface route to the popup so the
    /// parent does not flicker active/inactive while the popup holds keyboard focus.
    #[test]
    fn a_wayland_keyboard_enter_is_routed_by_its_surface() {
        let (parent, popup) = (0x1000_usize, 0x2000_usize);
        assert_eq!(
            keyboard_focus_surface(popup, parent, Some(popup)),
            KeyboardFocusSurface::Popup,
            "the popup's surface is the popup's"
        );
        assert_eq!(
            keyboard_focus_surface(parent, parent, Some(popup)),
            KeyboardFocusSurface::Parent
        );
        assert_eq!(
            keyboard_focus_surface(parent, parent, None),
            KeyboardFocusSurface::Parent
        );
        assert_eq!(
            keyboard_focus_surface(0, parent, Some(popup)),
            KeyboardFocusSurface::Other,
            "a destroyed (null) surface is neither"
        );
        assert_eq!(
            keyboard_focus_surface(popup, parent, None),
            KeyboardFocusSurface::Other,
            "a popup that is already gone is not the popup"
        );
    }

    /// `xdg_popup.grab` uses the opening input's serial (preferring key/button over pointer-enter
    /// serials rejected by strict compositors like Mutter).
    #[test]
    fn a_popup_grab_carries_the_serial_of_the_last_input() {
        assert_eq!(
            popup_grab_serial(42, 7),
            42,
            "the key that opened the popup, not the pointer's older serial"
        );
        assert_eq!(
            popup_grab_serial(0, 7),
            7,
            "no input serial recorded yet: the pointer's is all there is"
        );
    }

    /// Popovers in a multi-monitor parent clamp to the monitor containing the anchor control
    /// rather than the monitor containing most of the parent window.
    #[test]
    fn a_popover_anchored_on_a_second_monitor_stays_on_that_monitor() {
        // Parent at (1000, 100) on the left monitor, 1000 wide, so its right part
        // hangs over onto the right monitor; both monitors in parent coordinates.
        let screen = |x: f32| ScreenRects {
            bounds: LogicalRect::new(
                LogicalPosition::new(x, -100.0),
                LogicalSize::new(1920.0, 1080.0),
            ),
            work_area: LogicalRect::new(
                LogicalPosition::new(x, -100.0),
                LogicalSize::new(1920.0, 1040.0),
            ),
        };
        let (left, right) = (screen(-1000.0), screen(920.0));
        let swatch = LogicalRect::new(
            LogicalPosition::new(950.0, 500.0),
            LogicalSize::new(40.0, 20.0),
        );
        let bounds = popup_bounds(&[left, right], LogicalSize::new(1000.0, 600.0), swatch);
        assert_eq!(bounds, right.work_area, "the swatch is on the right monitor");

        let picker = placement_for(
            NodeId::new(3),
            swatch,
            &azul_core::transient::TransientWindowConfig::opened(),
        );
        let origin = picker.resolve_within(LogicalSize::new(300.0, 200.0), None, bounds);
        assert_eq!(
            (origin.x, origin.y),
            (950.0, 520.0),
            "the picker opens under its swatch, not slid back onto the left monitor"
        );
    }

    /// Popup offsets convert from parent logical px into backend screen units using DPI scale.
    #[test]
    fn a_popup_on_a_scaled_window_is_offset_in_screen_pixels() {
        let parent = FullWindowState::default();
        let w = open_window(0);
        let window = WindowToScreen::new(ScreenPoint::new(500.0, 300.0), 2.0);
        // Pin a 1920x1080 virtual screen so popup clamping stays independent of the host display.
        let screen = LogicalRect::new(LogicalPosition::new(-250.0, -150.0), LogicalSize::new(960.0, 540.0));
        let screens = [ScreenRects { bounds: screen, work_area: screen }];
        let (opts, _) = popup_create_options(
            0xABCD,
            &parent,
            &w,
            Dom::create_div(),
            None,
            false,
            Some(window),
            &screens,
        );
        assert_eq!(
            opts.window_state.position,
            WindowPosition::RelativeToParentWindow(PhysicalPosition::new(96, 144))
        );
        assert_eq!(
            opts.window_state.size.dimensions,
            LogicalSize::new(240.0, 160.0),
            "the size stays logical: the backend scales it like any window's"
        );
    }

    /// A popover is measured against the screen its anchor is on: for a window
    /// spanning a tall monitor and a short one, a swatch on the short one gets
    /// the short one's height as its room.
    #[test]
    fn a_popover_is_measured_against_the_screen_its_anchor_is_on() {
        let screen = |x: f32, height: f32| ScreenRects {
            bounds: LogicalRect::new(LogicalPosition::new(x, -100.0), LogicalSize::new(1920.0, height)),
            work_area: LogicalRect::new(
                LogicalPosition::new(x, -100.0),
                LogicalSize::new(1920.0, height),
            ),
        };
        let (tall, short) = (screen(-1000.0, 1440.0), screen(920.0, 900.0));
        let swatch = LogicalRect::new(LogicalPosition::new(950.0, 500.0), LogicalSize::new(40.0, 20.0));
        let room = popup_room(LogicalSize::new(1000.0, 600.0), &[tall, short], swatch);
        assert_eq!(room.height, 900.0 - 2.0 * POPUP_SCREEN_MARGIN);
    }

    /// A torn-off window follows the pointer in screen units: on a parent at
    /// twice the DPI a 20 x 10 logical drag moves it 40 x 20 pixels.
    #[test]
    fn a_torn_window_on_a_scaled_screen_follows_the_pointer() {
        let w = OpenTransientWindow {
            torn: Some(LogicalPosition::new(0.0, 0.0)),
            ..open_window(0)
        };
        let window = WindowToScreen::new(ScreenPoint::new(0.0, 0.0), 2.0);
        let (opts, mailbox) = toplevel_create_options(
            1,
            &FullWindowState::default(),
            &w,
            Dom::create_div(),
            "Palette",
            false,
            Some(window),
        );
        assert!(write(&mailbox, |d| {
            d.drag = Some(TearDrag {
                press_local: LogicalPosition::new(10.0, 10.0),
                origin_at_press: LogicalPosition::new(0.0, 0.0),
            });
        }));
        let mut state = opts.window_state;
        state.position = WindowPosition::Initialized(PhysicalPosition::new(100, 100));
        state.mouse_state.cursor_position =
            azul_core::window::CursorPosition::InWindow(LogicalPosition::new(30.0, 20.0));
        assert_eq!(
            tear_drag_move(&state, true),
            Some(WindowPosition::Initialized(PhysicalPosition::new(140, 120)))
        );
    }

    #[test]
    fn the_mailbox_carries_both_directions() {
        let w = open_window(0);
        let (opts, mailbox) = popup_create_options(
            1,
            &FullWindowState::default(),
            &w,
            Dom::create_div(),
            None,
            false,
            None,
            &[],
        );
        assert_eq!(poll_popup(&opts.window_state), PopupAction::Nothing);
        assert!(post_dismissed(&opts.window_state));
        assert_eq!(read(&mailbox, |d| d.dismissed), Some(true));
        assert!(write(&mailbox, |d| d.closed = true));
        assert_eq!(poll_popup(&opts.window_state), PopupAction::Close);
        // Non-popup windows have no mailbox and return no-op results.
        assert_eq!(
            poll_popup(&FullWindowState::default()),
            PopupAction::Nothing
        );
        assert!(!post_dismissed(&FullWindowState::default()));
    }
}
