//! E2E / debug-server host behavior tests for the headless backend.
//!
//! Verifies parity with `azul_layout::e2e::runner` so E2E scenarios running against a live
//! headless app (`AZ_BACKEND=headless AZ_E2E=<dir>`) support the same operations as in-process CI.

use core::sync::atomic::Ordering;

use super::*;

/// `<body>` with one silver 120x30 box: something to paint.
extern "C" fn one_box_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_css::{
        dynamic_selector::CssPropertyWithConditions,
        props::{
            layout::dimensions::{LayoutHeight, LayoutWidth},
            property::CssProperty,
        },
    };
    Dom::create_body().with_child(
        Dom::create_div().with_css_props(
            vec![
                CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(120.0))),
                CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(30.0))),
            ]
            .into(),
        ),
    )
}

/// Headless host publishes the damage-painted framebuffer so `assert_damage_sound` with
/// `pixel_identity: true` can compare it against a full repaint.
#[cfg(all(
    feature = "cpurender",
    any(feature = "debug-server", feature = "e2e-scripting")
))]
#[test]
fn a_headless_window_publishes_the_frame_it_painted_for_the_pixel_identity_check() {
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, one_box_layout);
    // What `AZ_E2E` / `AZ_DEBUG` switch on when the window opens.
    window.publish_presented_frame = true;
    window.regenerate_layout().expect("a painted frame");
    let _ = window.common.take_regeneration();

    let frame = window
        .cpu_backend
        .last_frame
        .as_ref()
        .expect("the CPU backend painted a frame");
    let lw = window.common.layout_window.as_ref().expect("layout window");
    let (w, h, rgba) = debug_server::e2e_presented_frame(lw)
        .expect("the painted frame is published for the pixel-identity check");
    assert_eq!((w, h), (frame.width(), frame.height()));
    assert!(
        rgba == frame.data(),
        "the published pixels are the painted ones"
    );
}

/// The copy costs a frame's worth of memory traffic per present, so a window
/// no script can ask about does not publish.
#[cfg(all(
    feature = "cpurender",
    any(feature = "debug-server", feature = "e2e-scripting")
))]
#[test]
fn a_headless_window_no_script_drives_publishes_no_frame() {
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, one_box_layout);
    window.publish_presented_frame = false;
    window.regenerate_layout().expect("a painted frame");
    let _ = window.common.take_regeneration();
    let lw = window.common.layout_window.as_ref().expect("layout window");
    assert!(debug_server::e2e_presented_frame(lw).is_none());
}

/// `<body>` with one 20x20 decoded picture.
extern "C" fn one_picture_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_core::resources::{ImageRef, RawImage, RawImageData, RawImageFormat};
    use azul_css::{
        dynamic_selector::CssPropertyWithConditions,
        props::{
            layout::dimensions::{LayoutHeight, LayoutWidth},
            property::CssProperty,
        },
    };
    let image = ImageRef::new_rawimage(RawImage {
        pixels: RawImageData::U8(vec![255u8, 0, 0, 255].repeat(4 * 4).into()),
        width: 4,
        height: 4,
        premultiplied_alpha: false,
        data_format: RawImageFormat::RGBA8,
        tag: b"e2e-host".to_vec().into(),
    })
    .expect("a 4x4 RGBA picture");
    Dom::create_body().with_child(
        Dom::create_image(image).with_css_props(
            vec![
                CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(20.0))),
                CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(20.0))),
            ]
            .into(),
        ),
    )
}

/// Headless does not populate renderer resource tables (`RendererResources`), so debug-visible
/// windows report display-list image counts for `assert_resource_counts`.
#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
#[test]
fn a_headless_window_a_script_drives_counts_the_pictures_its_lists_draw() {
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, one_picture_layout);
    // What `AZ_E2E` / `AZ_DEBUG` switch on when the window opens.
    window.publish_presented_frame = true;
    window.regenerate_layout().expect("a painted frame");
    let _ = window.common.take_regeneration();

    let lw = window.common.layout_window.as_ref().expect("layout window");
    let counts = debug_server::e2e_resource_counts(lw);
    assert_eq!(
        counts["images"], 1,
        "the picture the list draws: {counts:?}"
    );
    assert_eq!(counts["image_key_map"], 1, "{counts:?}");
}

/// Control test: a headless window without a debug server reads its (empty) renderer tables
/// rather than falling back to display-list counts.
#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
#[test]
fn a_headless_window_no_script_drives_reads_the_tables_of_its_renderer() {
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, one_picture_layout);
    window.publish_presented_frame = false;
    window.regenerate_layout().expect("a painted frame");
    let _ = window.common.take_regeneration();

    let lw = window.common.layout_window.as_ref().expect("layout window");
    let counts = debug_server::e2e_resource_counts(lw);
    assert_eq!(counts["images"], 0, "{counts:?}");
    assert_eq!(counts["image_key_map"], 0, "{counts:?}");
}

/// What [`record_window_id_layout`] saw.
struct SeenWindowId {
    id: String,
}

/// Records the window id its `layout()` was called for.
extern "C" fn record_window_id_layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    if let Some(mut seen) = data.downcast_mut::<SeenWindowId>() {
        seen.id = info.get_window_id().as_str().to_string();
    }
    Dom::create_body()
}

/// `WindowCreateOptions.window_state.window_id` is forwarded into every `layout()` callback so
/// apps with multiple windows (e.g. separate editors) can distinguish which window they build.
#[test]
fn a_layout_callback_is_told_which_window_it_builds() {
    let state = Arc::new(RefCell::new(RefAny::new(SeenWindowId {
        id: String::new(),
    })));
    let mut window = make_window_with(&state, record_window_id_layout);
    window
        .common
        .update_window_state(event::WindowStateSource::App, |ws| {
            ws.window_id = "azcalendar-editor-2".into();
        });
    window.regenerate_layout().expect("a layout pass");
    let _ = window.common.take_regeneration();

    let seen = state
        .borrow_mut()
        .downcast_ref::<SeenWindowId>()
        .map(|s| s.id.clone())
        .expect("the app state");
    assert_eq!(seen, "azcalendar-editor-2");
}

/// A two-item context menu.
fn copy_paste_menu() -> azul_core::menu::Menu {
    use azul_core::menu::{Menu, MenuItem, StringMenuItem};
    Menu::create(
        vec![
            MenuItem::String(StringMenuItem::create("Copy".into())),
            MenuItem::String(StringMenuItem::create("Paste".into())),
        ]
        .into(),
    )
}

/// Every text a window's root DOM shows.
fn texts_of(window: &HeadlessWindow) -> Vec<String> {
    let lw = window.common.layout_window.as_ref().expect("layout window");
    lw.layout_results
        .get(&azul_core::dom::DomId::ROOT_ID)
        .map(|r| {
            r.styled_dom
                .node_data
                .as_ref()
                .iter()
                .filter_map(|n| n.get_node_type().get_text())
                .map(|t| t.as_str().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Laid-out window with no open menus.
fn settled_window() -> HeadlessWindow {
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, one_box_layout);
    window.regenerate_layout().expect("a layout pass");
    let _ = window.common.take_regeneration();
    window
}

/// `show_menu_from_callback` spawns a child menu window pumped by the headless loop and
/// reachable by `window_id` from the debug server (matching the X11/Wayland fallback).
#[test]
fn a_menu_opened_in_a_headless_window_is_a_window_a_script_can_reach() {
    let mut window = settled_window();
    window.show_menu_from_callback(&copy_paste_menu(), LogicalPosition::new(20.0, 10.0), None);
    window.pump_children();

    assert_eq!(window.children.len(), 1, "the menu is a window of its own");
    let menu = &window.children[0];
    let ws = menu.common.current_window_state();
    assert_eq!(ws.window_id.as_str(), "azul-menu");
    assert_eq!(ws.flags.window_type, azul_core::window::WindowType::Menu);
    let texts = texts_of(menu);
    assert!(
        texts.iter().any(|t| t == "Copy") && texts.iter().any(|t| t == "Paste"),
        "the menu window shows its items: {texts:?}"
    );
}

/// A menu opened while another is open (a submenu, a second drop-down)
/// gets an id of its own, or a script could only ever reach the first.
#[test]
fn a_second_open_menu_gets_an_id_of_its_own() {
    let mut window = settled_window();
    window.show_menu_from_callback(&copy_paste_menu(), LogicalPosition::new(20.0, 10.0), None);
    window.pump_children();
    window.show_menu_from_callback(&copy_paste_menu(), LogicalPosition::new(60.0, 10.0), None);
    window.pump_children();

    let ids: Vec<String> = window
        .children
        .iter()
        .map(|c| {
            c.common
                .current_window_state()
                .window_id
                .as_str()
                .to_string()
        })
        .collect();
    assert_eq!(
        ids,
        vec!["azul-menu".to_string(), "azul-menu-2".to_string()]
    );
}

/// Layout passes so far (`FrameReport::layout_passes` counts every layout).
fn layout_passes(window: &HeadlessWindow) -> u32 {
    window
        .common
        .layout_window
        .as_ref()
        .expect("layout window")
        .frame_report
        .layout_passes
}

/// Timer and debug-server edits laid out by `process_timers_and_threads` skip a second layout
/// pass on the same frame so patched display lists are preserved (`layout_passes: 1`).
#[test]
fn a_relayout_only_frame_paints_the_layout_that_already_ran() {
    let mut window = settled_window();
    let before = layout_passes(&window);
    // What `process_timers_and_threads` does for an in-place edit.
    let mut debug_messages = None;
    window
        .incremental_relayout_dispatching(event::IncrementalRelayout::Restyle, &mut debug_messages)
        .expect("the relayout");
    window.common.request_relayout_only();
    assert_eq!(
        layout_passes(&window),
        before + 1,
        "harness: the edit's relayout ran"
    );

    window.service_frame(azul_core::events::ProcessEventResult::ShouldReRenderCurrentWindow);
    assert_eq!(
        layout_passes(&window),
        before + 1,
        "the frame paints the layout that already ran; it does not lay out again"
    );
}

/// A box whose background is the css-id image `e2e-live-img`.
extern "C" fn css_id_image_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body().with_child(
        Dom::create_div()
            .with_css("width: 80px; height: 60px; background-image: url(\"e2e-live-img\");"),
    )
}

/// Does the window's display list paint an image?
fn paints_an_image(window: &HeadlessWindow) -> bool {
    window
        .common
        .layout_window
        .as_ref()
        .and_then(|lw| lw.layout_results.get(&azul_core::dom::DomId::ROOT_ID))
        .is_some_and(|r| {
            r.display_list
                .items
                .iter()
                .any(|item| matches!(item, DisplayListItem::Image { .. }))
        })
}

/// Registering an image under a CSS ID referenced by a mounted node triggers
/// `ContentDirtyTier::RebuildDisplayList` and repaints the frame.
#[test]
fn registering_a_css_id_image_repaints_the_box_that_uses_it() {
    use azul_core::resources::{ImageRef, RawImage, RawImageData, RawImageFormat};

    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, css_id_image_layout);
    window.regenerate_layout().expect("a layout pass");
    let _ = window.common.take_regeneration();
    assert!(
        !paints_an_image(&window),
        "harness: nothing is registered under the id yet"
    );

    let image = ImageRef::new_rawimage(RawImage {
        pixels: RawImageData::U8(vec![255u8; 16 * 16 * 4].into()),
        width: 16,
        height: 16,
        premultiplied_alpha: false,
        data_format: RawImageFormat::RGBA8,
        tag: b"headless6-solid".to_vec().into(),
    })
    .expect("a solid image");
    let tier = window.apply_user_change(&azul_layout::callbacks::CallbackChange::AddImageToCache {
        id: "e2e-live-img".into(),
        image,
    });
    assert_eq!(
        tier,
        azul_core::events::ProcessEventResult::ShouldUpdateDisplayListCurrentWindow,
        "harness: the registration owes a display-list rebuild"
    );
    // What the loop's Phase 2 does once a timer (the debug server's) applied it.
    window.service_frame(azul_core::events::ProcessEventResult::ShouldReRenderCurrentWindow);

    assert!(
        paints_an_image(&window),
        "the box that references the id paints the image the frame after it was registered"
    );
}

/// A spinner: keyframe tracks that run for as long as it is shown.
extern "C" fn spinner_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body().with_child(azul_layout::widgets::spinner::Spinner::create().dom())
}

/// A laid-out spinner window whose animation clock is `scripted` or live,
/// with its animation drivers armed as a pass end arms them.
fn spinner_window(scripted: bool) -> HeadlessWindow {
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, spinner_layout);
    window.common.scripted_animation_clock = scripted;
    window.regenerate_layout().expect("a layout pass");
    let _ = window.common.take_regeneration();
    window.arm_animation_drivers_if_needed();
    window
}

fn css_driver_armed(window: &HeadlessWindow) -> bool {
    window.common.layout_window.as_ref().is_some_and(|lw| {
        lw.timers
            .contains_key(&azul_core::task::CSS_ANIMATION_TIMER_ID)
    })
}

/// Under `AZ_E2E`, the live wall-clock CSS animation driver stays disarmed so E2E scripts own the
/// animation clock via `tick_animations`.
#[test]
fn a_scripted_run_owns_the_animation_clock() {
    assert!(
        css_driver_armed(&spinner_window(false)),
        "harness: a live window arms the wall-clock driver for its spinner"
    );
    assert!(
        !css_driver_armed(&spinner_window(true)),
        "a scripted run's animations move only with its tick_animations"
    );
}

// Headless menus close on Escape or outside clicks, including nested submenus as a chain.

/// `window` with two menus open - a menu and a second one, as its submenu
/// would be: the chain.
fn window_with_two_open_menus() -> HeadlessWindow {
    let mut window = settled_window();
    window.show_menu_from_callback(&copy_paste_menu(), LogicalPosition::new(20.0, 10.0), None);
    window.pump_children();
    window.show_menu_from_callback(&copy_paste_menu(), LogicalPosition::new(60.0, 10.0), None);
    window.pump_children();
    assert_eq!(window.children.len(), 2, "harness: two menus are open");
    window
}

/// An Escape press in `window`, the way a backend's key handler runs it.
fn press_escape(window: &mut HeadlessWindow) {
    use azul_core::window::{OptionVirtualKeyCode, VirtualKeyCode};
    window.snapshot_window_state_baseline("test.escape");
    let keyboard = window.common.keyboard_state_mut();
    keyboard
        .pressed_virtual_keycodes
        .insert_hm_item(VirtualKeyCode::Escape);
    keyboard.current_virtual_keycode = OptionVirtualKeyCode::Some(VirtualKeyCode::Escape);
    keyboard.sync_modifiers();
    let _ = window.process_window_events(0);
}

#[test]
fn escape_in_a_headless_menu_closes_the_menu_and_its_chain() {
    let mut window = window_with_two_open_menus();
    press_escape(&mut window.children[1]);
    window.pump_children();
    assert!(
        window.children.is_empty(),
        "Escape leaves the menu, and the chain with it: {} menu(s) still open",
        window.children.len()
    );
}

#[test]
fn escape_in_the_window_that_owns_open_menus_closes_them() {
    let mut window = window_with_two_open_menus();
    press_escape(&mut window);
    window.pump_children();
    assert!(
        window.children.is_empty(),
        "an Escape that reached the owner leaves its menus: {} still open",
        window.children.len()
    );
}

/// `body > div` (300 x 200) whose presses and releases are counted.
extern "C" fn counted_box_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_core::events::HoverEventFilter;
    let counter = data
        .downcast_ref::<Arc<core::sync::atomic::AtomicUsize>>()
        .map(|c| c.clone())
        .expect("the counter");
    Dom::create_body().with_child(
        Dom::create_div()
            .with_css("width: 300px; height: 200px;")
            .with_callbacks(
                vec![
                    counting_callback(HoverEventFilter::MouseDown, &counter),
                    counting_callback(HoverEventFilter::MouseUp, &counter),
                ]
                .into(),
            ),
    )
}

#[test]
fn a_press_outside_open_menus_closes_them_and_reaches_nothing_under_it() {
    use core::sync::atomic::{AtomicUsize, Ordering};

    use azul_core::events::MouseButton;

    let counted = Arc::new(AtomicUsize::new(0));
    let state = Arc::new(RefCell::new(RefAny::new(counted.clone())));
    let mut window = make_window_with(&state, counted_box_layout);
    window.regenerate_layout().expect("a layout pass");
    let _ = window.common.take_regeneration();
    window.show_menu_from_callback(&copy_paste_menu(), LogicalPosition::new(20.0, 10.0), None);
    window.pump_children();
    assert_eq!(window.children.len(), 1, "harness: a menu is open");

    step(&mut window, HeadlessEvent::MouseMove { x: 150.0, y: 100.0 });
    step(
        &mut window,
        HeadlessEvent::MouseDown {
            button: MouseButton::Left,
        },
    );
    step(
        &mut window,
        HeadlessEvent::MouseUp {
            button: MouseButton::Left,
        },
    );
    window.pump_children();
    assert!(
        window.children.is_empty(),
        "a press outside the menu closes it"
    );
    assert_eq!(
        counted.load(Ordering::SeqCst),
        0,
        "the click that leaves a menu reaches nothing under it - neither its press nor its release"
    );

    // The menu is gone: the next click is the window's again.
    step(
        &mut window,
        HeadlessEvent::MouseDown {
            button: MouseButton::Left,
        },
    );
    step(
        &mut window,
        HeadlessEvent::MouseUp {
            button: MouseButton::Left,
        },
    );
    assert_eq!(
        counted.load(Ordering::SeqCst),
        2,
        "the box hears the next press and its release"
    );
}

/// What [`record_page_layout`] shows: an AzERP record with its delete
/// question open.
struct RecordPage {
    deleted: bool,
}

/// The question's Delete: the record goes, the page must follow.
extern "C" fn answer_delete(
    mut data: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    if let Some(mut page) = data.downcast_mut::<RecordPage>() {
        page.deleted = true;
    }
    azul_core::callbacks::Update::RefreshDom
}

/// `body > p` plus an open modal `<transient-window>` (no light-dismiss) containing a 120x40 Delete button.
extern "C" fn record_page_layout(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    record_page(data, answer_delete as usize)
}

/// [`record_page_layout`] with `answer` behind the question's Delete.
fn record_page(mut data: RefAny, answer: usize) -> Dom {
    use azul_core::{
        callbacks::{CoreCallback, CoreCallbackData},
        dom::{NodeData, NodeType},
        events::{EventFilter, HoverEventFilter},
        refany::OptionRefAny,
        transient::{TransientAnchor, TransientDismiss, TransientWindowConfig},
    };
    let deleted = data.downcast_ref::<RecordPage>().is_some_and(|p| p.deleted);
    let page = Dom::create_body().with_child(Dom::create_p_with_text(if deleted {
        "Deleted"
    } else {
        "Drill press"
    }));
    if deleted {
        return page;
    }
    let delete_button = Dom::create_div()
        .with_css("width: 120px; height: 40px;")
        .with_callbacks(
            vec![CoreCallbackData {
                event: EventFilter::Hover(HoverEventFilter::MouseUp),
                callback: CoreCallback {
                    cb: answer,
                    ctx: OptionRefAny::None,
                },
                refany: data.clone(),
            }]
            .into(),
        );
    let question = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
        TransientWindowConfig::opened()
            .with_anchor(TransientAnchor::Viewport)
            .with_dismiss(TransientDismiss::None),
    )))
    .with_child(delete_button);
    page.with_child(Dom::create_div().with_child(question))
}

/// The debug server's `click` op, as its timer runs it in the window a
/// script names: move, press and release at (60, 20) - the middle of the
/// question's Delete button - queued as one state sequence.
extern "C" fn debug_click_timer(
    _data: RefAny,
    mut info: azul_layout::timer::TimerCallbackInfo,
) -> azul_core::callbacks::TimerCallbackReturn {
    use azul_core::window::CursorPosition;
    let mut moved = info.callback_info.get_current_window_state().clone();
    moved.mouse_state.cursor_position = CursorPosition::InWindow(LogicalPosition::new(60.0, 20.0));
    let mut down = moved.clone();
    down.mouse_state.left_down = true;
    let mut up = down.clone();
    up.mouse_state.left_down = false;
    info.callback_info
        .queue_window_state_sequence(vec![moved, down, up].into());
    azul_core::callbacks::TimerCallbackReturn::terminate_unchanged()
}

/// A callback inside a transient modal returning `Update::RefreshDomAllWindows` rebuilds the
/// owner window even when invoked via the debug server timer (`process_timers_and_threads`).
#[test]
fn a_modal_button_that_changes_app_state_rebuilds_its_parent_window() {
    let (state, root) = click_the_questions_delete(record_page_layout);
    let deleted = state
        .borrow_mut()
        .downcast_ref::<RecordPage>()
        .is_some_and(|p| p.deleted);
    assert!(deleted, "harness: the click ran the question's Delete");
    let texts = texts_of(&root);
    assert!(
        texts.iter().any(|t| t == "Deleted") && !texts.iter().any(|t| t == "Drill press"),
        "the main window was rebuilt for the Delete inside its modal: {texts:?}"
    );
    assert!(
        root.children.is_empty(),
        "the question leaves with the rebuild that dropped it: {} window(s) still open",
        root.children.len()
    );
}

/// The record page under `layout` with its question open in a window of its own.
fn the_open_question(
    layout: azul_core::callbacks::LayoutCallbackType,
) -> (Arc<RefCell<RefAny>>, HeadlessWindow) {
    let state = Arc::new(RefCell::new(RefAny::new(RecordPage { deleted: false })));
    let mut root = make_window_with(&state, layout);
    root.regenerate_layout().expect("the page's first layout");
    let _ = root.common.take_regeneration();
    root.pump_children();
    assert_eq!(
        root.children.len(),
        1,
        "harness: the question is a window of its own"
    );
    assert_eq!(
        root.children[0]
            .common
            .current_window_state()
            .window_id
            .as_str(),
        "azul-transient",
        "harness: the question's window is the transient window"
    );
    (state, root)
}

/// [`the_open_question`] after a script's click on the question's Delete and six turns of the loop.
fn click_the_questions_delete(
    layout: azul_core::callbacks::LayoutCallbackType,
) -> (Arc<RefCell<RefAny>>, HeadlessWindow) {
    let (state, mut root) = the_open_question(layout);

    let get_time = azul_core::task::GetSystemTimeCallback {
        cb: azul_core::task::get_system_time_libstd,
    };
    root.children[0].start_timer(
        azul_core::task::TimerId::unique().id,
        azul_layout::timer::Timer::create(
            RefAny::new(()),
            debug_click_timer as azul_layout::timer::TimerCallbackType,
            get_time,
        ),
    );
    for _ in 0..6 {
        root.pump_children();
        root.pump_once(true);
    }
    (state, root)
}

/// A scene presses the button of a question (`in_window`): the question is a window of its own, with a debug timer of
/// its own, and it goes with the answer.
#[cfg(feature = "debug-server")]
#[test]
fn a_scene_presses_the_button_of_a_question_in_the_questions_window() {
    use std::sync::{mpsc, Mutex};

    use azul_layout::e2e::{
        create_debug_timer, AskedBy, DebugEvent, DebugRequest, DebugResponseData, E2eTest, ResponseData, TargetHints,
        DEBUG_TIMER_ID,
    };

    // The process's registry of windows is shared by every test of the binary: ids nobody else has.
    const SCENE: &str = "the scene that presses a button";
    const QUESTION: &str = "the question whose button is pressed";

    let (state, mut root) = the_open_question(record_page_layout);
    let (mut request_tx, request_rx) = spmc::channel();
    let get_time = azul_core::task::GetSystemTimeCallback {
        cb: azul_core::task::get_system_time_libstd,
    };
    let timer = |id: &str| {
        create_debug_timer(
            RefAny::new(()),
            get_time,
            request_rx.clone(),
            Arc::new(Mutex::new(azul_core::xml::ComponentMap::default())),
            id.to_string(),
        )
    };
    root.start_timer(DEBUG_TIMER_ID, timer(SCENE));
    root.children[0].start_timer(DEBUG_TIMER_ID, timer(QUESTION));

    let scene: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "the question is answered",
        "steps": [{
            "op": "in_window",
            "window_id": QUESTION,
            "closes": true,
            "steps": [{ "op": "wait_frame" }, { "op": "click", "x": 60, "y": 20 }],
        }],
    }))
    .expect("the scene can be read");
    let (response_tx, answers) = mpsc::channel();
    request_tx
        .send(DebugRequest {
            request_id: 1,
            event: DebugEvent::RunE2eTests { tests: vec![scene], snapshots: None, frozen_clock: false },
            asked_by: AskedBy::Person,
            window_id: Some(SCENE.to_string()),
            wait_for_render: false,
            dom_id: None,
            hints: TargetHints::default(),
            response_tx,
            answered: Mutex::new(None),
        })
        .expect("the channel has a receiver");

    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let answer = loop {
        root.pump_children();
        root.pump_once(true);
        if let Ok(answer) = answers.try_recv() {
            break answer;
        }
        assert!(std::time::Instant::now() < until, "the scene gave no answer");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let DebugResponseData::Ok { data: Some(ResponseData::E2eResults(answer)), .. } = answer else {
        panic!("the scene's results, not {answer:?}");
    };
    let step = &answer.results[0].steps[0];
    assert_eq!((step.status.as_str(), step.error.as_deref()), ("pass", None));
    assert!(
        state.borrow_mut().downcast_ref::<RecordPage>().is_some_and(|page| page.deleted),
        "the click ran the question's Delete"
    );
    assert!(root.children.is_empty(), "and the question is gone");
}

/// A "Don't Save" in a close guard's question: the edits go, and so does the window.
extern "C" fn answer_discard(
    mut data: RefAny,
    mut info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    if let Some(mut page) = data.downcast_mut::<RecordPage>() {
        page.deleted = true;
    }
    info.close_window();
    azul_core::callbacks::Update::RefreshDom
}

extern "C" fn discard_page_layout(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    record_page(data, answer_discard as usize)
}

/// Calling `CallbackInfo::close_window` inside a modal closes the owning parent window (and its popups).
#[test]
fn a_close_asked_from_a_modal_closes_the_window_that_owns_it() {
    let (state, root) = click_the_questions_delete(discard_page_layout);
    let discarded = state
        .borrow_mut()
        .downcast_ref::<RecordPage>()
        .is_some_and(|p| p.deleted);
    assert!(discarded, "harness: the click ran the question's answer");
    assert!(
        !root.is_open() || root.common.current_window_state().flags.close_requested,
        "the window that owns the modal closes"
    );
}

/// The thread [`answer_on_a_thread`] started has written back.
static WRITTEN_BACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn work_on_a_thread(
    _init: RefAny,
    mut sender: azul_layout::thread::ThreadSender,
    _receiver: azul_core::task::ThreadReceiver,
) {
    // Work that outlasts the answer's pass: the modal is gone before it ends.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let _sent = sender.send(azul_layout::thread::ThreadReceiveMsg::WriteBack(
        azul_layout::thread::ThreadWriteBackMsg::new(
            work_written_back as azul_layout::thread::WriteBackCallbackType,
            RefAny::new(()),
        ),
    ));
}

extern "C" fn work_written_back(
    _data: RefAny,
    _back: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    WRITTEN_BACK.store(true, Ordering::SeqCst);
    azul_core::callbacks::Update::RefreshDom
}

/// The question's answer closes the question and leaves its work to a thread: AzPhoto's
/// export sheet (OK), AzWriter's close guard (Save, then close once saved).
extern "C" fn answer_on_a_thread(
    mut data: RefAny,
    mut info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    if let Some(mut page) = data.downcast_mut::<RecordPage>() {
        page.deleted = true;
    }
    info.add_thread(
        azul_core::task::ThreadId::unique(),
        azul_layout::thread::Thread::create(
            RefAny::new(()),
            data.clone(),
            work_on_a_thread as azul_layout::thread::ThreadCallbackType,
        ),
    );
    azul_core::callbacks::Update::RefreshDom
}

extern "C" fn thread_page_layout(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    record_page(data, answer_on_a_thread as usize)
}

/// Threads started by a modal callback are adopted by the owning parent window so they outlive
/// modal dismissal.
#[test]
fn a_thread_a_modals_answer_starts_writes_back_after_the_modal_closed() {
    WRITTEN_BACK.store(false, Ordering::SeqCst);
    let (state, mut root) = click_the_questions_delete(thread_page_layout);
    let answered = state
        .borrow_mut()
        .downcast_ref::<RecordPage>()
        .is_some_and(|p| p.deleted);
    assert!(answered, "harness: the click ran the question's answer");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !WRITTEN_BACK.load(Ordering::SeqCst) && std::time::Instant::now() < end {
        root.pump_children();
        root.pump_once(true);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        WRITTEN_BACK.load(Ordering::SeqCst),
        "the thread the modal's answer started wrote back after the modal closed ({} window(s) \
         open besides the owner)",
        root.children.len()
    );
}

/// The menu item [`start_work_from_a_menu_item`] was picked.
static MENU_ITEM_PICKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The thread it started has written back.
static MENU_WORK_WRITTEN_BACK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

extern "C" fn menu_work_on_a_thread(
    _init: RefAny,
    mut sender: azul_layout::thread::ThreadSender,
    _receiver: azul_core::task::ThreadReceiver,
) {
    // Work that outlasts the pick: the menu is gone before it ends (AzDrive's search waits for
    // the typing to pause first).
    std::thread::sleep(std::time::Duration::from_millis(300));
    let _sent = sender.send(azul_layout::thread::ThreadReceiveMsg::WriteBack(
        azul_layout::thread::ThreadWriteBackMsg::new(
            menu_work_written_back as azul_layout::thread::WriteBackCallbackType,
            RefAny::new(()),
        ),
    ));
}

extern "C" fn menu_work_written_back(
    _data: RefAny,
    _back: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    MENU_WORK_WRITTEN_BACK.store(true, Ordering::SeqCst);
    azul_core::callbacks::Update::RefreshDom
}

/// A menu item's callback that leaves the app's work to a thread: AzDrive's Saved searches
/// (the search it runs again), its Refine menus (the search with the new choice).
extern "C" fn start_work_from_a_menu_item(
    data: RefAny,
    mut info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    MENU_ITEM_PICKED.store(true, Ordering::SeqCst);
    info.add_thread(
        azul_core::task::ThreadId::unique(),
        azul_layout::thread::Thread::create(
            RefAny::new(()),
            data.clone(),
            menu_work_on_a_thread as azul_layout::thread::ThreadCallbackType,
        ),
    );
    azul_core::callbacks::Update::RefreshDom
}

/// Threads started by a window-based menu item callback are transferred to the owning window
/// when the menu closes.
#[test]
fn a_thread_a_menu_items_callback_starts_writes_back_after_the_menu_closed() {
    use azul_core::menu::{Menu, MenuItem, StringMenuItem};

    MENU_ITEM_PICKED.store(false, Ordering::SeqCst);
    MENU_WORK_WRITTEN_BACK.store(false, Ordering::SeqCst);
    let mut window = settled_window();
    let menu = Menu::create(
        vec![MenuItem::String(
            StringMenuItem::create("Search again".into())
                .with_callback(RefAny::new(()), start_work_from_a_menu_item as usize),
        )]
        .into(),
    );
    window.show_menu_from_callback(&menu, LogicalPosition::new(20.0, 10.0), None);
    window.pump_children();
    assert_eq!(window.children.len(), 1, "harness: the menu is open");

    pick_the_menus_first_item(&mut window);
    assert!(
        MENU_ITEM_PICKED.load(Ordering::SeqCst),
        "harness: the press picked the menu's item"
    );
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !MENU_WORK_WRITTEN_BACK.load(Ordering::SeqCst) && std::time::Instant::now() < end {
        window.pump_children();
        window.pump_once(true);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        window.children.is_empty(),
        "harness: the menu closed when its item was picked"
    );
    assert!(
        MENU_WORK_WRITTEN_BACK.load(Ordering::SeqCst),
        "the thread the menu item's callback started wrote back after the menu closed"
    );
}

/// Picks the first item of the menu `window` has open - a press in the middle of the item, in
/// the menu's own window, as a user's click arrives - and gives `window` its turn, which takes
/// the closed menu down.
fn pick_the_menus_first_item(window: &mut HeadlessWindow) {
    use azul_core::events::MouseButton;

    // The middle of the first item: below the frame's line and padding, half an item down.
    let metrics =
        crate::desktop::menu_renderer::MenuMetrics::from_system_style(&window.common.system_style);
    let x = metrics.border_width + metrics.pad_h + 8.0;
    let y = metrics.border_width + metrics.frame_pad_v + metrics.item_height / 2.0;
    step(&mut window.children[0], HeadlessEvent::MouseMove { x, y });
    step(
        &mut window.children[0],
        HeadlessEvent::MouseDown {
            button: MouseButton::Left,
        },
    );
    step(
        &mut window.children[0],
        HeadlessEvent::MouseUp {
            button: MouseButton::Left,
        },
    );
    window.pump_children();
}

/// What the search box of [`search_box_layout`] shows before a saved search fills it.
const TYPED_QUERY: &str = "old query";

/// `body > TextInput#query`: AzDrive's address-bar search box, which its Saved searches fill.
extern "C" fn search_box_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_layout::widgets::text_input::TextInput;
    Dom::create_body().with_child(
        TextInput::create()
            .with_text(TYPED_QUERY.into())
            .dom()
            .with_id("query".into()),
    )
}

/// The timer [`run_a_saved_search_from_a_menu_item`] starts.
extern "C" fn saved_search_timer(
    _data: RefAny,
    _info: azul_layout::timer::TimerCallbackInfo,
) -> azul_core::callbacks::TimerCallbackReturn {
    azul_core::callbacks::TimerCallbackReturn::continue_unchanged()
}

/// Layout callback reproducing a menu action that updates the owner's search input, title, and timer.
extern "C" fn run_a_saved_search_from_a_menu_item(
    _data: RefAny,
    mut info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    use azul_core::{
        dom::{DomId, DomNodeId},
        styled_dom::NodeHierarchyItemId,
    };

    if let Some(field) = info.get_node_id_by_id_attribute(DomId::ROOT_ID, "query") {
        azul_layout::widgets::text_input::TextInput::set_text_in(
            &mut info,
            DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(field)),
            },
            "invoices".into(),
        );
    }
    let mut state = info.get_current_window_state().clone();
    state.title = "Search results".into();
    info.modify_window_state(state);
    info.add_timer(
        azul_core::task::TimerId::unique(),
        azul_layout::timer::Timer::create(
            RefAny::new(()),
            saved_search_timer as azul_layout::timer::TimerCallbackType,
            azul_core::task::GetSystemTimeCallback {
                cb: azul_core::task::get_system_time_libstd,
            },
        ),
    );
    azul_core::callbacks::Update::DoNothing
}

/// Window-based fallback menu callbacks execute against the owning window's state (inputs,
/// title, timers) rather than the transient menu window.
#[test]
fn a_menu_items_callback_acts_on_the_window_that_opened_the_menu() {
    use azul_core::menu::{Menu, MenuItem, StringMenuItem};

    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, search_box_layout);
    window.regenerate_layout().expect("a layout pass");
    window.regenerate_layout().expect("settle");
    let _ = window.common.take_regeneration();
    assert!(
        texts_of(&window).iter().any(|t| t == TYPED_QUERY),
        "harness: the search box shows its text: {:?}",
        texts_of(&window)
    );

    let menu = Menu::create(
        vec![MenuItem::String(
            StringMenuItem::create("Saved: invoices".into()).with_callback(
                RefAny::new(()),
                run_a_saved_search_from_a_menu_item as usize,
            ),
        )]
        .into(),
    );
    window.show_menu_from_callback(&menu, LogicalPosition::new(20.0, 10.0), None);
    window.pump_children();
    assert_eq!(window.children.len(), 1, "harness: the menu is open");

    pick_the_menus_first_item(&mut window);
    assert!(
        window.children.is_empty(),
        "harness: the menu closed when its item was picked"
    );

    let texts = texts_of(&window);
    assert!(
        texts.iter().any(|t| t == "invoices") && !texts.iter().any(|t| t == TYPED_QUERY),
        "the search box of the window that opened the menu shows the saved search: {texts:?}"
    );
    assert_eq!(
        window.common.current_window_state().title.as_str(),
        "Search results",
        "the title the item set is the title of the window that opened the menu"
    );
    let timer_runs_here = window.common.layout_window.as_ref().is_some_and(|lw| {
        lw.timers
            .values()
            .any(|t| t.callback.cb as usize == saved_search_timer as usize)
    });
    assert!(
        timer_runs_here,
        "the timer the item started runs in the window that opened the menu"
    );
}

/// Escape in the owner window does not silently close `<transient-window>` modals as fallback
/// menus (which are `WindowType::Menu` windows without a mailbox).
#[test]
fn an_escape_in_the_owner_of_an_open_modal_does_not_close_it_as_a_menu() {
    let state = Arc::new(RefCell::new(RefAny::new(RecordPage { deleted: false })));
    let mut root = make_window_with(&state, record_page_layout);
    root.regenerate_layout().expect("the page's first layout");
    let _ = root.common.take_regeneration();
    root.pump_children();
    assert_eq!(root.children.len(), 1, "harness: the question is open");

    press_escape(&mut root);
    root.pump_children();
    assert_eq!(
        root.children.len(),
        1,
        "the question has no Escape of its own (dismiss=none), so it stays open: the owner \
         closed it as if it were a menu"
    );
}

/// What [`about_page_layout`] shows: azlin-appkit's settings page with its
/// About box, a `Modal` the app keeps open while `open` says so.
struct AboutPage {
    open: bool,
    closes: usize,
}

/// The Modal's `on_close`: the app drops its flag (azlin-appkit's
/// `on_about_close` prints `<APP>_ABOUT closed` here).
extern "C" fn about_closed(
    mut data: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
    state: azul_layout::widgets::modal::ModalState,
) -> azul_core::callbacks::Update {
    if let Some(mut page) = data.downcast_mut::<AboutPage>() {
        page.open = state.open;
        page.closes += 1;
    }
    azul_core::callbacks::Update::RefreshDom
}

/// `body > p "Settings"` and the About box: a `Modal` holding one line.
extern "C" fn about_page_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_layout::widgets::modal::{Modal, ModalOnCloseCallbackType};
    let open = data.downcast_ref::<AboutPage>().is_some_and(|p| p.open);
    let on_close: ModalOnCloseCallbackType = about_closed;
    Dom::create_body()
        .with_child(Dom::create_p_with_text("Settings"))
        .with_child(
            Modal::create(Dom::create_p_with_text("AzReview 0.1.0"))
                .with_title("About AzReview".into())
                .with_open(open)
                .with_on_close(data.clone(), on_close)
                .dom(),
        )
}

/// Keys forwarded from the owner to an open transient popup are replayed immediately in the
/// headless loop so Escape closes the modal and fires `Dismissed`.
#[test]
fn escape_in_the_owner_of_a_modal_dialog_closes_it_and_tells_the_app() {
    let state = Arc::new(RefCell::new(RefAny::new(AboutPage {
        open: true,
        closes: 0,
    })));
    let mut root = make_window_with(&state, about_page_layout);
    root.regenerate_layout().expect("the page's first layout");
    let _ = root.common.take_regeneration();
    root.pump_children();
    assert_eq!(
        root.children.len(),
        1,
        "harness: the About box is a window of its own"
    );
    root.pump_children();

    press_escape(&mut root);
    for _ in 0..6 {
        root.pump_children();
        root.pump_once(true);
    }

    let (open, closes) = state
        .borrow_mut()
        .downcast_ref::<AboutPage>()
        .map(|p| (p.open, p.closes))
        .expect("the page");
    assert_eq!(
        (open, closes),
        (false, 1),
        "the modal's Escape closed it and its on_close told the app, once"
    );
    assert!(
        root.children.is_empty(),
        "the About box is gone: {} window(s) still open",
        root.children.len()
    );
}

/// What [`drag_and_drop_layout`] counts: the source's DragStarts, the
/// target's Drops.
struct DragAndDrop {
    starts: usize,
    drops: usize,
}

extern "C" fn dnd_drag_start(
    mut data: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    if let Some(mut d) = data.downcast_mut::<DragAndDrop>() {
        d.starts += 1;
    }
    azul_core::callbacks::Update::DoNothing
}

extern "C" fn dnd_drag_over(
    _data: RefAny,
    mut info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    info.accept_drop();
    azul_core::callbacks::Update::DoNothing
}

extern "C" fn dnd_drop(
    mut data: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    if let Some(mut d) = data.downcast_mut::<DragAndDrop>() {
        d.drops += 1;
    }
    azul_core::callbacks::Update::DoNothing
}

/// `body` (8 px UA margin) with a draggable 120x40 source at the top and a
/// 120x40 drop target 60 px under it - AzTasks' planned month in miniature
/// (a task dragged onto a day).
extern "C" fn drag_and_drop_layout(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_core::{
        callbacks::{CoreCallback, CoreCallbackData},
        dom::AttributeType,
        events::{EventFilter, HoverEventFilter},
        refany::OptionRefAny,
    };
    let on = |event: HoverEventFilter, cb: usize| CoreCallbackData {
        event: EventFilter::Hover(event),
        callback: CoreCallback {
            cb,
            ctx: OptionRefAny::None,
        },
        refany: data.clone(),
    };
    Dom::create_body()
        .with_child(
            Dom::create_div()
                .with_css("width: 120px; height: 40px;")
                .with_attribute(AttributeType::Draggable(true))
                .with_callbacks(
                    vec![on(HoverEventFilter::DragStart, dnd_drag_start as usize)].into(),
                ),
        )
        .with_child(
            Dom::create_div()
                .with_css("width: 120px; height: 40px; margin-top: 60px;")
                .with_callbacks(
                    vec![
                        on(HoverEventFilter::DragOver, dnd_drag_over as usize),
                        on(HoverEventFilter::Drop, dnd_drop as usize),
                    ]
                    .into(),
                ),
        )
}

/// [`drag_and_drop_layout`] with the source holding its words in a span, as
/// AzTasks' planned task does: the press lands on selectable text.
extern "C" fn drag_text_and_drop_layout(data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let mut dom = drag_and_drop_layout(data, info);
    if let Some(source) = dom.children.as_mut().first_mut() {
        source.add_child(Dom::create_span_with_text("Water the ferns"));
    }
    dom
}

extern "C" fn dnd_press_rebuilds(
    _data: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    azul_core::callbacks::Update::RefreshDom
}

/// [`drag_text_and_drop_layout`] with a source a click selects, as AzTasks'
/// planned task is: it takes the focus, and its press asks for a new DOM
/// (the app marks the task selected) while the button is still down.
extern "C" fn drag_selects_and_drops_layout(data: RefAny, info: LayoutCallbackInfo) -> Dom {
    use azul_core::{
        callbacks::{CoreCallback, CoreCallbackData},
        dom::TabIndex,
        events::{EventFilter, HoverEventFilter},
        refany::OptionRefAny,
    };
    let press = CoreCallbackData {
        event: EventFilter::Hover(HoverEventFilter::MouseDown),
        callback: CoreCallback {
            cb: dnd_press_rebuilds as usize,
            ctx: OptionRefAny::None,
        },
        refany: data.clone(),
    };
    let mut dom = drag_text_and_drop_layout(data, info);
    if let Some(source) = dom.children.as_mut().first_mut() {
        source.root.set_tab_index(TabIndex::Auto);
        source.root.add_callback(press.event, press.refany, press.callback.cb);
    }
    dom
}

/// The debug server's `mouse_down` / `mouse_move` / `mouse_up` ops, as a
/// script drags: a press on the source at (60, 28), moves down a frame each,
/// the release on the target at (60, 128).
extern "C" fn debug_drag_timer(
    _data: RefAny,
    mut info: azul_layout::timer::TimerCallbackInfo,
) -> azul_core::callbacks::TimerCallbackReturn {
    use azul_core::window::CursorPosition;
    let at = |state: &azul_layout::window_state::FullWindowState, y: f32, down: bool| {
        let mut s = state.clone();
        s.mouse_state.cursor_position = CursorPosition::InWindow(LogicalPosition::new(60.0, y));
        s.mouse_state.left_down = down;
        s
    };
    let base = info.callback_info.get_current_window_state().clone();
    let mut states = vec![at(&base, 28.0, false), at(&base, 28.0, true)];
    for y in [34.0, 50.0, 80.0, 110.0, 128.0] {
        states.push(at(&base, y, true));
    }
    states.push(at(&base, 128.0, false));
    info.callback_info
        .queue_window_state_sequence(states.into());
    azul_core::callbacks::TimerCallbackReturn::terminate_unchanged()
}

/// Scripted pointer ops (`ModifyWindowState`, `QueueWindowStateSequence`) record input samples
/// with the gesture manager (`record_input_sample`) so `detect_drag` fires `DragStart`.
#[test]
fn a_scripted_drag_from_a_draggable_node_drops_on_the_target_under_the_release() {
    let state = Arc::new(RefCell::new(RefAny::new(DragAndDrop {
        starts: 0,
        drops: 0,
    })));
    let mut window = make_window_with(&state, drag_and_drop_layout);
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();

    let get_time = azul_core::task::GetSystemTimeCallback {
        cb: azul_core::task::get_system_time_libstd,
    };
    window.start_timer(
        azul_core::task::TimerId::unique().id,
        azul_layout::timer::Timer::create(
            RefAny::new(()),
            debug_drag_timer as azul_layout::timer::TimerCallbackType,
            get_time,
        ),
    );
    for _ in 0..4 {
        window.pump_once(true);
    }

    let (starts, drops) = state
        .borrow_mut()
        .downcast_ref::<DragAndDrop>()
        .map(|d| (d.starts, d.drops))
        .expect("the counters");
    assert_eq!(
        starts, 1,
        "the press on the source and the moves past the threshold are a drag"
    );
    assert_eq!(drops, 1, "the release over the target drops there");
}

/// A press on the words inside a draggable node drags the node, as in a
/// browser: the text in it is not selected by that drag (AzTasks' planned
/// task, whose title is a span, never dropped on another day).
#[test]
fn a_scripted_drag_from_the_words_of_a_draggable_node_drops_on_the_target() {
    let state = Arc::new(RefCell::new(RefAny::new(DragAndDrop {
        starts: 0,
        drops: 0,
    })));
    let mut window = make_window_with(&state, drag_text_and_drop_layout);
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();

    let get_time = azul_core::task::GetSystemTimeCallback {
        cb: azul_core::task::get_system_time_libstd,
    };
    window.start_timer(
        azul_core::task::TimerId::unique().id,
        azul_layout::timer::Timer::create(
            RefAny::new(()),
            debug_drag_timer as azul_layout::timer::TimerCallbackType,
            get_time,
        ),
    );
    for _ in 0..4 {
        window.pump_once(true);
    }

    let (starts, drops) = state
        .borrow_mut()
        .downcast_ref::<DragAndDrop>()
        .map(|d| (d.starts, d.drops))
        .expect("the counters");
    assert_eq!(starts, 1, "the press on the words and the moves are the node's drag");
    assert_eq!(drops, 1, "the release over the target drops there");
}

/// A press that selects the dragged node (it takes the focus and the app
/// asks for a new DOM while the button is down) still drags it and drops
/// on the target (AzTasks' planned task, dragged onto another day).
#[test]
fn a_scripted_drag_whose_press_rebuilds_the_dom_still_drops_on_the_target() {
    let state = Arc::new(RefCell::new(RefAny::new(DragAndDrop {
        starts: 0,
        drops: 0,
    })));
    let mut window = make_window_with(&state, drag_selects_and_drops_layout);
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();

    let get_time = azul_core::task::GetSystemTimeCallback {
        cb: azul_core::task::get_system_time_libstd,
    };
    window.start_timer(
        azul_core::task::TimerId::unique().id,
        azul_layout::timer::Timer::create(
            RefAny::new(()),
            debug_drag_timer as azul_layout::timer::TimerCallbackType,
            get_time,
        ),
    );
    for _ in 0..6 {
        window.pump_once(true);
    }

    let (starts, drops) = state
        .borrow_mut()
        .downcast_ref::<DragAndDrop>()
        .map(|d| (d.starts, d.drops))
        .expect("the counters");
    assert_eq!(starts, 1, "the press and the moves are the node's drag");
    assert_eq!(drops, 1, "the release over the target drops there");
}

/// How many DoubleClicks [`double_click_layout`]'s box heard.
struct DoubleClicks {
    count: usize,
}

extern "C" fn count_double_click(
    mut data: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    if let Some(mut d) = data.downcast_mut::<DoubleClicks>() {
        d.count += 1;
    }
    azul_core::callbacks::Update::DoNothing
}

/// `body` with one 120x40 box that counts its DoubleClicks (AzReader's
/// library tile opens its book on one).
extern "C" fn double_click_layout(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_core::{
        callbacks::{CoreCallback, CoreCallbackData},
        events::{EventFilter, HoverEventFilter},
        refany::OptionRefAny,
    };
    Dom::create_body().with_child(
        Dom::create_div()
            .with_css("width: 120px; height: 40px;")
            .with_callbacks(
                vec![CoreCallbackData {
                    event: EventFilter::Hover(HoverEventFilter::DoubleClick),
                    callback: CoreCallback {
                        cb: count_double_click as usize,
                        ctx: OptionRefAny::None,
                    },
                    refany: data.clone(),
                }]
                .into(),
            ),
    )
}

/// The debug server's `double_click` op: two press / release cycles at the
/// box's centre, each its own window-state change.
extern "C" fn debug_double_click_timer(
    _data: RefAny,
    mut info: azul_layout::timer::TimerCallbackInfo,
) -> azul_core::callbacks::TimerCallbackReturn {
    use azul_core::window::CursorPosition;
    let mut state = info.callback_info.get_current_window_state().clone();
    state.mouse_state.cursor_position = CursorPosition::InWindow(LogicalPosition::new(60.0, 28.0));
    for _ in 0..2 {
        state.mouse_state.left_down = true;
        info.callback_info.modify_window_state(state.clone());
        state.mouse_state.left_down = false;
        info.callback_info.modify_window_state(state.clone());
    }
    azul_core::callbacks::TimerCallbackReturn::terminate_unchanged()
}

/// Scripted `double_click` relies on gesture-session double-click detection without injecting a
/// duplicate synthetic `DoubleClick`.
#[test]
fn two_scripted_press_release_cycles_on_one_spot_are_one_double_click() {
    let state = Arc::new(RefCell::new(RefAny::new(DoubleClicks { count: 0 })));
    let mut window = make_window_with(&state, double_click_layout);
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();

    let get_time = azul_core::task::GetSystemTimeCallback {
        cb: azul_core::task::get_system_time_libstd,
    };
    window.start_timer(
        azul_core::task::TimerId::unique().id,
        azul_layout::timer::Timer::create(
            RefAny::new(()),
            debug_double_click_timer as azul_layout::timer::TimerCallbackType,
            get_time,
        ),
    );
    for _ in 0..4 {
        window.pump_once(true);
    }

    let count = state
        .borrow_mut()
        .downcast_ref::<DoubleClicks>()
        .map(|d| d.count)
        .expect("the counter");
    assert_eq!(
        count, 1,
        "two press / release cycles on one spot are one double click"
    );
}

/// [`selecting_tile_layout`]'s state: the tile's selection and its opens.
struct SelectingTile {
    selected: bool,
    opened: usize,
}

extern "C" fn select_the_tile(
    mut data: RefAny,
    mut info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    // AzDrive's `on_place_click`: the click is the tile's alone.
    info.stop_propagation();
    if let Some(mut t) = data.downcast_mut::<SelectingTile>() {
        t.selected = true;
    }
    azul_core::callbacks::Update::RefreshDom
}

extern "C" fn open_the_tile(
    mut data: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    if let Some(mut t) = data.downcast_mut::<SelectingTile>() {
        t.opened += 1;
    }
    azul_core::callbacks::Update::RefreshDom
}

/// Focusable 120x40 tile selected on click (rebuilding DOM with extra preceding nodes that shift
/// its node ID) and opened on double-click.
extern "C" fn selecting_tile_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_core::{
        callbacks::{CoreCallback, CoreCallbackData},
        events::{EventFilter, HoverEventFilter},
        refany::OptionRefAny,
    };
    let selected = data.downcast_ref::<SelectingTile>().is_some_and(|t| t.selected);
    let hook = |filter: HoverEventFilter, cb: usize| CoreCallbackData {
        event: EventFilter::Hover(filter),
        callback: CoreCallback {
            cb,
            ctx: OptionRefAny::None,
        },
        refany: data.clone(),
    };
    let tile = Dom::create_div()
        .with_css("width: 120px; height: 40px;")
        .with_tab_index(azul_core::dom::TabIndex::Auto)
        .with_callbacks(
            vec![
                hook(HoverEventFilter::Click, select_the_tile as usize),
                hook(HoverEventFilter::DoubleClick, open_the_tile as usize),
            ]
            .into(),
        )
        .with_child(Dom::create_div().with_css("width: 24px; height: 24px;"));
    let mut body = Dom::create_body();
    if selected {
        body.add_child(Dom::create_div().with_css("display: none;"));
        body.add_child(Dom::create_div().with_css("display: none;"));
    }
    // The pane around the tile takes clicks too (a click on its empty space clears the
    // selection): the tile's click stops before it.
    let pane = Dom::create_div()
        .with_callbacks(vec![hook(HoverEventFilter::Click, select_the_tile as usize)].into())
        .with_child(tile);
    body.with_child(pane)
}

/// Stopping propagation on `Click` stops only `Click` dispatch, allowing `DoubleClick` on the
/// same second release to run.
#[test]
fn a_click_that_stops_its_propagation_leaves_the_double_click_of_the_same_release_alone() {
    let state = Arc::new(RefCell::new(RefAny::new(SelectingTile {
        selected: false,
        opened: 0,
    })));
    let mut window = make_window_with(&state, selecting_tile_layout);
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();

    let get_time = azul_core::task::GetSystemTimeCallback {
        cb: azul_core::task::get_system_time_libstd,
    };
    window.start_timer(
        azul_core::task::TimerId::unique().id,
        azul_layout::timer::Timer::create(
            RefAny::new(()),
            debug_double_click_timer as azul_layout::timer::TimerCallbackType,
            get_time,
        ),
    );
    for _ in 0..4 {
        window.pump_once(true);
    }

    let (selected, opened) = state
        .borrow_mut()
        .downcast_ref::<SelectingTile>()
        .map(|t| (t.selected, t.opened))
        .expect("the tile's state");
    assert!(selected, "harness: the first click selected the tile");
    assert_eq!(opened, 1, "the double-click opened the tile once");
}

/// The question's "Close": what a CloseGuard's Don't Save does, and what
/// AzWriter's save write-back does after a Save the question started.
extern "C" fn close_from_the_question(
    _data: RefAny,
    mut info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    info.close_window();
    azul_core::callbacks::Update::DoNothing
}

/// `body > p` and a `<transient-window open>` covering the viewport with no
/// light-dismiss - a `Modal` - whose only content is a 120x40 button at its
/// top-left that closes the window.
extern "C" fn closing_question_layout(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_core::{
        callbacks::{CoreCallback, CoreCallbackData},
        dom::{NodeData, NodeType},
        events::{EventFilter, HoverEventFilter},
        refany::OptionRefAny,
        transient::{TransientAnchor, TransientDismiss, TransientWindowConfig},
    };
    let close_button = Dom::create_div()
        .with_css("width: 120px; height: 40px;")
        .with_callbacks(
            vec![CoreCallbackData {
                event: EventFilter::Hover(HoverEventFilter::MouseUp),
                callback: CoreCallback {
                    cb: close_from_the_question as usize,
                    ctx: OptionRefAny::None,
                },
                refany: data.clone(),
            }]
            .into(),
        );
    let question = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
        TransientWindowConfig::opened()
            .with_anchor(TransientAnchor::Viewport)
            .with_dismiss(TransientDismiss::None),
    )))
    .with_child(close_button);
    Dom::create_body()
        .with_child(Dom::create_p_with_text("Report.md"))
        .with_child(Dom::create_div().with_child(question))
}

/// Calling `close_window()` inside a save-guard modal closes the owning window rather than only
/// the modal popup.
#[test]
fn close_window_from_inside_a_modal_closes_the_window_that_owns_it() {
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut root = make_window_with(&state, closing_question_layout);
    root.regenerate_layout().expect("the page's first layout");
    let _ = root.common.take_regeneration();
    root.pump_children();
    assert_eq!(
        root.children.len(),
        1,
        "harness: the question is a window of its own"
    );

    let get_time = azul_core::task::GetSystemTimeCallback {
        cb: azul_core::task::get_system_time_libstd,
    };
    root.children[0].start_timer(
        azul_core::task::TimerId::unique().id,
        azul_layout::timer::Timer::create(
            RefAny::new(()),
            debug_click_timer as azul_layout::timer::TimerCallbackType,
            get_time,
        ),
    );
    for _ in 0..8 {
        if !root.is_open() {
            break;
        }
        root.pump_children();
        root.pump_once(true);
    }
    assert!(
        !root.is_open(),
        "close_window() inside the modal closes the window that owns it ({} popup(s) open)",
        root.children.len()
    );
}
