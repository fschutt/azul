//! A window with ONE surface (a phone) shows its `<transient-window>`s inside itself, end to end
//! through the headless shell: no child window is queued, the node is laid out over the page at the
//! box the engine placed, a press outside it or Escape dismisses it and tells the app, a press inside
//! it does not.
//!
//! The window is a desktop headless window put on a phone display (`WindowFlags::display_preset`,
//! the test hook of the display API): the same file of a scenario runs on every host. It runs the real
//! `PlatformWindow::regenerate_layout` and `process_window_events`, as every backend does.

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use azul::desktop::shell2::{common::event::PlatformWindow, headless::HeadlessWindow};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo, RelayoutReason, Update},
    display_features::DisplayPreset,
    dom::{Dom, DomId, DomNodeId, NodeData, NodeType},
    events::{ComponentEventFilter, EventFilter},
    geom::{LogicalPosition, LogicalSize},
    icon::{IconProviderHandle, SharedIconProvider},
    refany::RefAny,
    resources::AppConfig,
    transient::{TransientDismiss, TransientWindowConfig},
    window::{CursorPosition, VirtualKeyCode},
};
use azul_layout::{
    callbacks::{Callback, CallbackInfo},
    window_state::WindowCreateOptions,
};
use rust_fontconfig::FcFontCache;

/// App state: whether the popup is open, how often its `Dismissed` handler ran, and how often the
/// page's own button heard a click.
struct PickerState {
    open: bool,
    modal: bool,
    dismissed_calls: Arc<AtomicUsize>,
    presses: Arc<AtomicUsize>,
    /// The page closes its own page on Escape (a page-stack UI) and says so (`prevent_default`).
    page_takes_escape: bool,
    escapes: Arc<AtomicUsize>,
    /// How many of those Escapes were the system's BACK (`CallbackInfo::is_system_back`).
    back_escapes: Arc<AtomicUsize>,
}

/// The page's own Escape handler (`window` level, as an app's page stack has it): it takes the key.
extern "C" fn on_page_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let escape = info.get_current_keyboard_state().current_virtual_keycode.into_option()
        == Some(VirtualKeyCode::Escape);
    if !escape {
        return Update::DoNothing;
    }
    let from_back = info.is_system_back();
    let takes = data.downcast_mut::<PickerState>().is_some_and(|s| {
        s.escapes.fetch_add(1, Ordering::SeqCst);
        if from_back {
            s.back_escapes.fetch_add(1, Ordering::SeqCst);
        }
        s.page_takes_escape
    });
    if takes {
        info.prevent_default();
    }
    Update::DoNothing
}

/// The page's own button: a click on it counts.
extern "C" fn on_page_button(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(s) = data.downcast_mut::<PickerState>() {
        s.presses.fetch_add(1, Ordering::SeqCst);
    }
    Update::DoNothing
}

/// The app's reaction to the engine closing the popup for it: drop the flag.
extern "C" fn on_dismissed(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<PickerState>() {
        s.dismissed_calls.fetch_add(1, Ordering::SeqCst);
        s.open = false;
    }
    Update::RefreshDom
}

/// A swatch at (40, 40), 60 x 24, with a popup anchored to it: a 240 x 160 panel.
extern "C" fn picker_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let (open, modal) = data
        .downcast_ref::<PickerState>()
        .map_or((false, false), |s| (s.open, s.modal));
    let cfg = if open {
        TransientWindowConfig::opened()
    } else {
        TransientWindowConfig::closed()
    }
    .with_anchor(if modal {
        azul_core::transient::TransientAnchor::Dialog
    } else {
        azul_core::transient::TransientAnchor::Bottom
    })
    .with_dismiss(if modal {
        TransientDismiss::None
    } else {
        TransientDismiss::Outside
    });
    let mut node = NodeData::create_node(NodeType::TransientWindow(cfg));
    node.add_callback(
        EventFilter::Component(ComponentEventFilter::Dismissed),
        data.clone(),
        Callback {
            cb: on_dismissed,
            ctx: azul_core::refany::OptionRefAny::None,
        }
        .to_core(),
    );
    let popup = Dom::create_from_data(node).with_child(
        Dom::create_div()
            .with_ids_and_classes(
                vec![azul_core::dom::IdOrClass::Class("panel".into())].into(),
            )
            .with_css("width: 240px; height: 160px; background: white;".into()),
    );
    let swatch = Dom::create_div()
        .with_css("width: 60px; height: 24px; margin: 40px; background: #e66465;".into())
        .with_child(popup);
    // The page's own button, well away from the popup.
    let button = Dom::create_div()
        .with_ids_and_classes(
            vec![azul_core::dom::IdOrClass::Class("page-button".into())].into(),
        )
        .with_css("width: 120px; height: 40px; margin-left: 100px; margin-top: 300px; background: #3366cc;".into())
        .with_callback(
            EventFilter::Hover(azul_core::events::HoverEventFilter::MouseUp),
            data.clone(),
            Callback {
                cb: on_page_button,
                ctx: azul_core::refany::OptionRefAny::None,
            }
            .to_core(),
        );
    let mut body = Dom::create_body().with_css("margin: 0;".into());
    body.root.add_callback(
        EventFilter::Window(azul_core::events::WindowEventFilter::VirtualKeyDown),
        data.clone(),
        Callback {
            cb: on_page_key,
            ctx: azul_core::refany::OptionRefAny::None,
        }
        .to_core(),
    );
    body.with_child(swatch).with_child(button)
}

fn headless(options: WindowCreateOptions, app_data: Arc<RefCell<RefAny>>) -> HeadlessWindow {
    let fc_cache = Arc::new(FcFontCache::default());
    let mut handle = IconProviderHandle::default();
    handle.set_resolver(azul_layout::icon::default_icon_resolver);
    let icon_provider = SharedIconProvider::from_handle(handle);
    HeadlessWindow::new(
        options,
        app_data,
        azul::desktop::shell2::common::event::SharedUndoManager::new(),
        AppConfig::default(),
        icon_provider,
        fc_cache,
        None,
    )
    .expect("HeadlessWindow construction must succeed")
}

/// A headless window of a Pixel 8's size, put on its display: a window with one surface.
fn phone(open: bool, preset: DisplayPreset) -> HeadlessWindow {
    phone_with(open, false, preset)
}

fn phone_with(open: bool, modal: bool, preset: DisplayPreset) -> HeadlessWindow {
    let app_data = Arc::new(RefCell::new(RefAny::new(PickerState {
        open,
        modal,
        dismissed_calls: Arc::new(AtomicUsize::new(0)),
        presses: Arc::new(AtomicUsize::new(0)),
        page_takes_escape: false,
        escapes: Arc::new(AtomicUsize::new(0)),
        back_escapes: Arc::new(AtomicUsize::new(0)),
    })));
    let mut options = WindowCreateOptions::default();
    options.window_state.size.dimensions = LogicalSize::new(412.0, 915.0);
    options.window_state.flags.display_preset = preset;
    let cb: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom = picker_layout;
    options.window_state.layout_callback = LayoutCallback::create(cb);
    headless(options, app_data)
}

fn dismissed_calls(window: &HeadlessWindow) -> usize {
    let mut app = window.common.app_data.borrow_mut();
    app.downcast_ref::<PickerState>()
        .map_or(usize::MAX, |s| s.dismissed_calls.load(Ordering::SeqCst))
}

fn app_says_open(window: &HeadlessWindow) -> bool {
    let mut app = window.common.app_data.borrow_mut();
    app.downcast_ref::<PickerState>().is_some_and(|s| s.open)
}

fn open_windows(window: &HeadlessWindow) -> usize {
    window
        .get_layout_window()
        .unwrap()
        .transient_windows
        .open_windows()
        .len()
}

fn rect_of_class(window: &HeadlessWindow, class: &str) -> Option<azul_core::geom::LogicalRect> {
    let lw = window.get_layout_window().unwrap();
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    let node = (0..nodes.len())
        .map(azul_core::id::NodeId::new)
        .find(|n| {
            nodes[*n]
                .get_ids_and_classes()
                .iter()
                .any(|c| c.as_class() == Some(class))
        })?;
    lw.get_node_rect_in_viewport(DomNodeId {
        dom: DomId::ROOT_ID,
        node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(node)),
    })
}

fn panel_rect(window: &HeadlessWindow) -> Option<azul_core::geom::LogicalRect> {
    rect_of_class(window, "panel")
}

/// The middle of the page's own button, where a finger would land.
fn page_button_centre(window: &HeadlessWindow) -> LogicalPosition {
    let rect = rect_of_class(window, "page-button").expect("the page's button is laid out");
    LogicalPosition::new(
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}

fn press_at(window: &mut HeadlessWindow, x: f32, y: f32) {
    window.snapshot_window_state_baseline("test.press");
    window.common.mouse_state_mut().cursor_position =
        CursorPosition::InWindow(LogicalPosition::new(x, y));
    window.common.mouse_state_mut().left_down = true;
    let _ = window.process_window_events(0);
    window.snapshot_window_state_baseline("test.release");
    window.common.mouse_state_mut().left_down = false;
    let _ = window.process_window_events(0);
}

/// On a phone no window is made for the popup: the shell has nothing to queue, the engine shows the
/// node itself over the page, below its swatch, at the size it measured.
#[test]
fn a_popup_of_a_phone_is_no_window_but_a_box_in_the_page() {
    let mut parent = phone(true, DisplayPreset::Pixel8);
    parent.regenerate_layout().expect("layout");

    assert!(
        parent.pending_window_creates.is_empty(),
        "a phone opens no second window: {}",
        parent.pending_window_creates.len()
    );
    assert_eq!(open_windows(&parent), 1);
    let w = parent.get_layout_window().unwrap().transient_windows.open_windows()[0].clone();
    assert!(w.overlay.is_some() && w.has_no_surface(), "an overlay: {w:?}");

    let rect = panel_rect(&parent).expect("the panel is laid out in this window");
    assert!(
        (rect.size.width - 240.0).abs() < 1.0 && (rect.size.height - 160.0).abs() < 1.0,
        "at the size the engine measured: {rect:?}"
    );
    assert!((rect.origin.x - 40.0).abs() < 1.0, "left edges lined up with the swatch: {rect:?}");
    // The Pixel 8 has a 48 px status bar: the page starts under it, the swatch is 40 px in.
    assert!(
        (rect.origin.y - (48.0 + 40.0 + 24.0)).abs() < 1.5,
        "right under the swatch: {rect:?}"
    );
}

/// The same window on a desktop (no preset) is as it always was: a child window is queued.
#[test]
fn the_same_popup_on_a_desktop_is_still_a_window() {
    let mut parent = phone(true, DisplayPreset::Off);
    parent.regenerate_layout().expect("layout");
    assert_eq!(parent.pending_window_creates.len(), 1);
    assert!(panel_rect(&parent).is_none(), "its content is not laid out in this window");
}

/// A press outside the box dismisses it, once: the node is held closed although the app still says
/// `open`, and the app's `Dismissed` handler runs and drops its flag.
#[test]
fn a_press_outside_a_phones_popup_dismisses_it_and_tells_the_app() {
    let mut parent = phone(true, DisplayPreset::Pixel8);
    parent.regenerate_layout().expect("layout");
    assert_eq!(open_windows(&parent), 1);

    // Inside the panel: nothing.
    press_at(&mut parent, 100.0, 150.0);
    assert_eq!(open_windows(&parent), 1, "a press inside it keeps it");

    // Outside it.
    press_at(&mut parent, 300.0, 800.0);
    assert_eq!(open_windows(&parent), 0, "the press outside closed it");

    parent.regenerate_layout().expect("drain the Dismissed event");
    assert_eq!(dismissed_calls(&parent), 1, "the app heard it once");
    assert!(!app_says_open(&parent), "and dropped its flag");
    assert!(panel_rect(&parent).is_none(), "it is gone from the page");
    assert!(parent.pending_window_creates.is_empty());
}

/// Escape dismisses it.
#[test]
fn escape_dismisses_a_phones_popup() {
    let mut parent = phone(true, DisplayPreset::Pixel8);
    parent.regenerate_layout().expect("layout");
    parent.snapshot_window_state_baseline("test.escape");
    parent.common.keyboard_state_mut().pressed_virtual_keycodes =
        vec![VirtualKeyCode::Escape].into();
    let _ = parent.process_window_events(0);
    assert_eq!(open_windows(&parent), 0);
    parent.regenerate_layout().expect("drain");
    assert_eq!(dismissed_calls(&parent), 1);
}

/// Flipping the app's `open` across rebuilds shows and hides the box in the SAME window.
#[test]
fn flipping_open_shows_and_hides_the_box() {
    let mut parent = phone(false, DisplayPreset::Pixel8);
    parent.regenerate_layout().expect("layout 1: closed");
    assert!(panel_rect(&parent).is_none());

    {
        let mut app = parent.common.app_data.borrow_mut();
        app.downcast_mut::<PickerState>().unwrap().open = true;
    }
    parent.request_regeneration(RelayoutReason::RefreshDom);
    parent.regenerate_layout().expect("layout 2: open");
    assert!(panel_rect(&parent).is_some(), "shown");
    assert!(parent.pending_window_creates.is_empty());

    {
        let mut app = parent.common.app_data.borrow_mut();
        app.downcast_mut::<PickerState>().unwrap().open = false;
    }
    parent.request_regeneration(RelayoutReason::RefreshDom);
    parent.regenerate_layout().expect("layout 3: closed");
    assert!(panel_rect(&parent).is_none(), "hidden again");
}

fn presses(window: &HeadlessWindow) -> usize {
    let mut app = window.common.app_data.borrow_mut();
    app.downcast_ref::<PickerState>()
        .map_or(usize::MAX, |s| s.presses.load(Ordering::SeqCst))
}

/// Press-and-release at `pos` in the window, through the real event path (hit test included).
fn click_at(window: &mut HeadlessWindow, pos: LogicalPosition) {
    window.snapshot_window_state_baseline("test.move");
    window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(pos);
    window.update_hit_test_at(pos);
    let _ = window.process_window_events(0);
    window.snapshot_window_state_baseline("test.down");
    window.common.mouse_state_mut().left_down = true;
    let _ = window.process_window_events(0);
    window.snapshot_window_state_baseline("test.up");
    window.common.mouse_state_mut().left_down = false;
    let _ = window.process_window_events(0);
}

/// THE modal: the page under a dialog is inert. A press on the page's own button reaches the scrim
/// the dialog's node is, not the button; the dialog stays up (a modal has no light dismiss). Once the
/// app closes it, the button is the page's again.
#[test]
fn the_page_under_a_phones_modal_dialog_is_inert() {
    let mut window = phone_with(true, true, DisplayPreset::Pixel8);
    window.regenerate_layout().expect("layout");
    assert!(window.pending_window_creates.is_empty(), "no second window");
    assert_eq!(open_windows(&window), 1);

    // Click the middle of the page's button: under the scrim, the press lands on the scrim.
    let button = page_button_centre(&window);
    click_at(&mut window, button);
    assert_eq!(presses(&window), 0, "the page heard nothing: the scrim took the press");
    assert_eq!(open_windows(&window), 1, "and a modal is not light-dismissed");

    {
        let mut app = window.common.app_data.borrow_mut();
        app.downcast_mut::<PickerState>().unwrap().open = false;
    }
    window.request_regeneration(RelayoutReason::RefreshDom);
    window.regenerate_layout().expect("layout: closed");
    let button = page_button_centre(&window);
    click_at(&mut window, button);
    assert_eq!(presses(&window), 1, "the button is the page's again");
}

/// The soft keyboard comes up AFTER a modal dialog opened - a field of the dialog took the focus, the system showed the
/// keyboard - while the app's DOM stays the DOM it was. The shell's layout pass may not keep the retained layout then: the sheet
/// stands on the keyboard (the emulator's first run: the sheet stayed at the bottom of the screen, behind the keyboard).
#[test]
fn a_sheet_moves_onto_a_keyboard_that_comes_up_after_it() {
    use azul_css::{
        props::basic::pixel::{OptionPixelValue, PixelValue},
        system::SafeAreaInsets,
    };

    let mut window = phone_with(true, true, DisplayPreset::Pixel8);
    window.regenerate_layout().expect("layout");
    let before = rect_of_class(&window, azul_layout::transient_overlay::SHEET_CLASS).expect("the sheet");
    assert!(
        before.origin.y + before.size.height > 880.0,
        "no keyboard: the sheet stands at the bottom of the window: {before:?}"
    );

    // What the shell writes when the system tells it the keyboard's height, and asks for a pass.
    window.common.layout_window.as_mut().unwrap().safe_area_insets = SafeAreaInsets {
        keyboard: OptionPixelValue::Some(PixelValue::px(300.0)),
        ..SafeAreaInsets::default()
    };
    window.request_regeneration(RelayoutReason::RefreshDom);
    window.regenerate_layout().expect("layout: the keyboard is up");

    let after = rect_of_class(&window, azul_layout::transient_overlay::SHEET_CLASS).expect("the sheet");
    assert!(
        (after.origin.y + after.size.height - (915.0 - 300.0)).abs() < 1.5,
        "the sheet's bottom edge is the keyboard's top edge (615): {after:?}"
    );
}

fn escapes(window: &HeadlessWindow) -> usize {
    let mut app = window.common.app_data.borrow_mut();
    app.downcast_ref::<PickerState>()
        .map_or(usize::MAX, |s| s.escapes.load(Ordering::SeqCst))
}

fn back_escapes(window: &HeadlessWindow) -> usize {
    let mut app = window.common.app_data.borrow_mut();
    app.downcast_ref::<PickerState>()
        .map_or(usize::MAX, |s| s.back_escapes.load(Ordering::SeqCst))
}

fn page_takes_escape(window: &HeadlessWindow, takes: bool) {
    let mut app = window.common.app_data.borrow_mut();
    app.downcast_mut::<PickerState>().unwrap().page_takes_escape = takes;
}

/// BACK is the app's first: a page that closes itself on Escape takes it, and the shell stays.
#[test]
fn back_is_offered_to_the_page_first_and_a_page_that_takes_it_keeps_the_app() {
    use azul::desktop::shell2::common::event::BackOutcome;
    let mut window = phone(false, DisplayPreset::Pixel8);
    window.regenerate_layout().expect("layout");
    page_takes_escape(&window, true);
    let (outcome, _) = window.press_back();
    assert_eq!(escapes(&window), 1, "the page heard it as an Escape");
    assert_eq!(outcome, BackOutcome::Consumed, "and it said it took it (prevent_default)");
}

/// The first node with `class`, as the page was laid out.
fn node_of_class(window: &HeadlessWindow, class: &str) -> DomNodeId {
    let lw = window.get_layout_window().unwrap();
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    let node = (0..nodes.len())
        .map(azul_core::id::NodeId::new)
        .find(|n| {
            nodes[*n]
                .get_ids_and_classes()
                .iter()
                .any(|c| c.as_class() == Some(class))
        })
        .expect("the node");
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(node)),
    }
}

fn focused(window: &HeadlessWindow) -> Option<DomNodeId> {
    window
        .get_layout_window()
        .and_then(|lw| lw.focus_manager.get_focused_node().copied())
}

/// A control that has the focus does not swallow BACK: the Escape a BACK is would clear the focus (its default
/// action), and a BACK that only blurred a field changed nothing on the screen - the compose window of a mail app
/// stayed on top, with its body focused, until the second press. The page hears the key, nothing takes it, the
/// window leaves, and the focus is where it was.
#[test]
fn back_is_not_swallowed_by_a_control_that_has_the_focus() {
    use azul::desktop::shell2::common::event::BackOutcome;
    let mut window = phone(false, DisplayPreset::Pixel8);
    window.regenerate_layout().expect("layout");
    let button = node_of_class(&window, "page-button");
    window
        .common
        .layout_window
        .as_mut()
        .unwrap()
        .focus_manager
        .set_focused_node_for(azul_core::window::PRIMARY_POINTER_SEAT, Some(button));
    assert_eq!(focused(&window), Some(button), "the button has the focus");

    let (outcome, _) = window.press_back();
    assert_eq!(escapes(&window), 1, "the page heard the key");
    assert_eq!(outcome, BackOutcome::Leave, "a focused control is no reason to stay");
    assert_eq!(focused(&window), Some(button), "and BACK did not clear the focus");
}

/// A widget that gives Escape a meaning of its own (a terminal's ESC byte) can tell the system's BACK, which reaches the app as an
/// Escape, from a keyboard's Escape: `CallbackInfo::is_system_back` is true for the key pass of a BACK and for nothing else.
#[test]
fn a_callback_can_tell_the_system_back_from_a_keyboards_escape() {
    let mut window = phone(false, DisplayPreset::Pixel8);
    window.regenerate_layout().expect("layout");

    let _ = window.press_back();
    assert_eq!(escapes(&window), 1, "the page heard the Escape of the BACK");
    assert_eq!(back_escapes(&window), 1, "and the key of a BACK says it is one");

    let _ = window.press_shortcut_keys(&[VirtualKeyCode::Escape], "test.escape");
    assert_eq!(escapes(&window), 2, "a keyboard's Escape reaches the page as well");
    assert_eq!(back_escapes(&window), 1, "and is no BACK");
}

/// BACK with nothing in the app to take it leaves, as the system does.
#[test]
fn back_with_nothing_to_take_it_leaves() {
    use azul::desktop::shell2::common::event::BackOutcome;
    let mut window = phone(false, DisplayPreset::Pixel8);
    window.regenerate_layout().expect("layout");
    let (outcome, _) = window.press_back();
    assert_eq!(escapes(&window), 1, "the page heard it, and did nothing with it");
    assert_eq!(outcome, BackOutcome::Leave);
}

/// With a popup open, BACK closes the popup - the page does not hear it - and the shell stays; the
/// next BACK is the page's.
#[test]
fn back_closes_the_top_popup_first_and_only_then_goes_to_the_page() {
    use azul::desktop::shell2::common::event::BackOutcome;
    let mut window = phone(true, DisplayPreset::Pixel8);
    window.regenerate_layout().expect("layout");
    page_takes_escape(&window, true);
    assert_eq!(open_windows(&window), 1);

    let (outcome, _) = window.press_back();
    assert_eq!(outcome, BackOutcome::Consumed, "a popup took it");
    assert_eq!(open_windows(&window), 0, "and closed");
    assert_eq!(escapes(&window), 0, "the page under a popup you work in did not hear the key");
    window.regenerate_layout().expect("drain the Dismissed event");
    assert_eq!(dismissed_calls(&window), 1, "the app heard the dismissal");

    let (outcome, _) = window.press_back();
    assert_eq!(escapes(&window), 1, "now the page hears it");
    assert_eq!(outcome, BackOutcome::Consumed);
}
