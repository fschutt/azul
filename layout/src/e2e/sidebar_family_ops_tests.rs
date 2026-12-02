//! The sidebar family under a pointer and a finger, through the REAL dispatcher on a headless window: the press in the rail's hit
//! slop, the swipe inward that opens the drawer, the tap on what is left of a pushed view, and the Preview's border and grip
//! dragged by the mouse and by a finger. The coordinates are exact (the family is the whole window: no scrolled page between the
//! layout and the pointer), and every step that moves a box asserts what the layout shows.
//!
//! The scenarios of `examples/azul-widgets/e2e/sidebar.json` drive the same widgets inside a long scrolled page, where a pointer
//! op needs window coordinates that the page's scroll offset decides; what a drag, a swipe and a press are, is decided here.
//!
//! The pages: a 1000 x 600 desktop window with the rail at the left (18 px) and the Preview docked at the right (320 px), a 400 x
//! 800 phone window with the Preview's bottom pane (130 px at its peek) and a 411 x 700 phone window with the drawer open.

use azul_core::{callbacks::Update, dom::Dom, refany::RefAny, styled_dom::StyledDom};
use azul_css::AzString;

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::{
    callbacks::CallbackInfo,
    widgets::{
        app_frame::AppFrame,
        location_bar::{LocationBar, LocationEvent, LocationEventKind, LocationOnEventCallbackType},
        preview::{Preview, PreviewEvent, PreviewEventKind, PreviewOnEventCallbackType},
        sidebar::{
            Sidebar, SidebarEvent, SidebarEventKind, SidebarOnEventCallbackType, SidebarRow, SidebarSection,
        },
        sidebar_layout::{FormFactor, SidebarState},
    },
};

/// What the app was told, in order.
#[derive(Default, Clone)]
struct Told {
    sidebar: Vec<SidebarEvent>,
    preview: Vec<PreviewEvent>,
    location: Vec<LocationEvent>,
    /// The clicks of the diagnostic pages' plain nodes.
    plain: u32,
}

/// The app's sidebar callback, as an app writes it: it notes the event and does not rebuild.
extern "C" fn sidebar_record(mut data: RefAny, _info: CallbackInfo, event: SidebarEvent) -> Update {
    if let Some(mut told) = data.downcast_mut::<Told>() {
        told.sidebar.push(event);
    }
    Update::DoNothing
}

/// The app's location callback.
extern "C" fn location_record(mut data: RefAny, _info: CallbackInfo, event: LocationEvent) -> Update {
    if let Some(mut told) = data.downcast_mut::<Told>() {
        told.location.push(event);
    }
    Update::DoNothing
}

/// The app's Preview callback.
extern "C" fn preview_record(mut data: RefAny, _info: CallbackInfo, event: PreviewEvent) -> Update {
    if let Some(mut told) = data.downcast_mut::<Told>() {
        told.preview.push(event);
    }
    Update::DoNothing
}

/// The window: the whole frame (sidebar, a 40 px header, the body and the Preview) in a box that spans it.
fn page(told: &RefAny, form: FormFactor, state: SidebarState, width: f32, height: f32) -> StyledDom {
    let sidebar = Sidebar::create()
        .with_section(
            SidebarSection::create(AzString::from("Drives"))
                .with_row(SidebarRow::create(AzString::from("This computer")).with_icon(AzString::from("computer")).with_tag(1))
                .with_row(SidebarRow::create(AzString::from("Azul Drive")).with_icon(AzString::from("cloud")).with_tag(2)),
        )
        .with_label(AzString::from("Places"))
        .with_state(state)
        .with_form(form)
        .with_on_event(told.clone(), sidebar_record as SidebarOnEventCallbackType);
    let sidebar = if form == FormFactor::Phone { sidebar.with_frame_width(width) } else { sidebar };
    let preview = Preview::create(Dom::create_div(), Dom::create_div().with_css("height: 900px;"))
        .with_title(AzString::from("Preview"))
        .with_on_event(told.clone(), preview_record as PreviewOnEventCallbackType);
    let frame = AppFrame::create(Dom::create_div().with_css("height: 40px;"), Dom::create_div())
        .with_sidebar(sidebar)
        .with_preview(preview)
        .with_form(form);
    let root = Dom::create_div()
        .with_css(&format!("position: relative; width: {width}px; height: {height}px;"))
        .with_child(frame.dom());
    let mut dom = Dom::create_body().with_child(root);
    let (css, _) = azul_css::parser2::new_from_str(&format!(
        "* {{ margin: 0; padding: 0; }} body {{ width: {width}px; height: {height}px; }}"
    ));
    StyledDom::create(&mut dom, css)
}

/// The window: the location block alone, its field open (`name_as_placeholder`: it opens empty and says the name).
fn location_page(told: &RefAny, name_as_placeholder: bool) -> StyledDom {
    let bar = LocationBar::create(AzString::from("Fonts"))
        .with_editing(true, AzString::from(""))
        .with_name_as_placeholder(name_as_placeholder)
        .with_form(FormFactor::Desktop)
        .with_on_event(told.clone(), location_record as LocationOnEventCallbackType);
    let root = Dom::create_div()
        .with_css("position: relative; width: 600px; height: 120px;")
        .with_child(bar.dom());
    let mut dom = Dom::create_body().with_child(root);
    let (css, _) =
        azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 600px; height: 120px; }");
    StyledDom::create(&mut dom, css)
}

fn frame() -> serde_json::Value {
    serde_json::json!({ "op": "wait_frame" })
}

fn tick(ms: u64) -> serde_json::Value {
    serde_json::json!({ "op": "tick_ms", "ms": ms })
}

fn mouse(op: &str, x: f32, y: f32) -> serde_json::Value {
    serde_json::json!({ "op": op, "x": x, "y": y, "button": "left" })
}

fn touch(op: &str, x: f32, y: f32) -> serde_json::Value {
    serde_json::json!({ "op": op, "id": 0, "x": x, "y": y })
}

fn touch_end() -> serde_json::Value {
    serde_json::json!({ "op": "touch_end", "id": 0 })
}

fn layout_is(selector: &str, property: &str, px: f64) -> serde_json::Value {
    serde_json::json!({
        "op": "assert_layout",
        "selector": selector,
        "property": property,
        "expected": px,
        "tolerance": 1.0,
    })
}

/// Run `steps` on the page `build` makes, in a `width` x `height` window; say what the app was told.
fn run_page(
    name: &str,
    (width, height): (u16, u16),
    steps: &[serde_json::Value],
    build: impl FnOnce(&RefAny) -> StyledDom,
) -> (E2eTestResult, Told) {
    let mut told = RefAny::new(Told::default());
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": width, "window_height": height, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(build(&told)));
    let seen = told.downcast_ref::<Told>().map(|t| t.clone()).unwrap_or_default();
    (result, seen)
}

/// Run `steps` on the family's page for `form` and `state` in a `width` x `height` window.
fn run(
    name: &str,
    (form, state): (FormFactor, SidebarState),
    window: (u16, u16),
    steps: &[serde_json::Value],
) -> (E2eTestResult, Told) {
    run_page(name, window, steps, |told| page(told, form, state, f32::from(window.0), f32::from(window.1)))
}

/// Every failing step, one line each: the assertion message a red run prints.
fn failures(result: &E2eTestResult) -> String {
    result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| format!("  step {} `{}`: {}", s.step_index, s.op, s.error.clone().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn told_text(told: &Told) -> String {
    format!(
        "the sidebar was told {:?}, the preview {:?}, the location {:?}",
        told.sidebar, told.preview, told.location
    )
}

fn assert_passes(result: &E2eTestResult, told: &Told) {
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "scenario '{}' failed:\n{}\n{}",
        result.name,
        failures(result),
        told_text(told)
    );
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0
}

const DESKTOP: (FormFactor, SidebarState) = (FormFactor::Desktop, SidebarState::Rail);
const DESKTOP_WINDOW: (u16, u16) = (1000, 600);
const PHONE: (FormFactor, SidebarState) = (FormFactor::Phone, SidebarState::Rail);
const PHONE_WINDOW: (u16, u16) = (400, 800);

// ---- the rail: the hit slop and the swipe ----

#[test]
fn a_click_in_the_slop_beside_the_rail_is_the_buttons_and_one_past_it_is_not() {
    // The rail is 18 px wide; its first button reaches 18 px inward over the main view, invisibly (the slop). The click on the
    // slop's centre is the button's: the app is told its row; a click 12 px past the slop's edge is the main view's.
    let (result, told) = run(
        "slop_click",
        DESKTOP,
        DESKTOP_WINDOW,
        &[
            frame(),
            layout_is(".__azul-native-sidebar-rail", "width", 18.0),
            serde_json::json!({ "op": "click", "selector": ".__azul-native-sidebar-slop" }),
            frame(),
        ],
    );
    assert_passes(&result, &told);
    let first = told.sidebar.first().copied().expect("the click in the slop reported a row");
    assert_eq!((first.kind, first.index, first.tag), (SidebarEventKind::RowClicked, 0, 1), "{}", told_text(&told));
    assert_eq!(told.sidebar.len(), 1, "one report: {}", told_text(&told));
}

#[test]
fn a_click_past_the_slop_is_the_main_views_and_reports_nothing() {
    // The first button's row is about y 22; the slop ends 18 px past the rail's edge (x 36): x 48 is the main view's.
    let (result, told) = run(
        "slop_past",
        DESKTOP,
        DESKTOP_WINDOW,
        &[frame(), mouse("mouse_move", 48.0, 22.0), mouse("mouse_down", 48.0, 22.0), frame(), mouse("mouse_up", 48.0, 22.0), frame()],
    );
    assert_passes(&result, &told);
    assert!(told.sidebar.is_empty(), "the main view took it: {}", told_text(&told));
}

#[test]
fn a_finger_swiping_inward_from_the_rail_asks_for_the_drawer_once() {
    // Down on the rail (x 5), inward 10 px at a time: the third step is 25 px inward, past the swipe's 24 px.
    let (result, told) = run(
        "swipe_touch",
        DESKTOP,
        DESKTOP_WINDOW,
        &[
            frame(),
            touch("touch_start", 5.0, 22.0),
            frame(),
            touch("touch_move", 15.0, 22.0),
            frame(),
            touch("touch_move", 25.0, 22.0),
            frame(),
            touch("touch_move", 35.0, 22.0),
            frame(),
            touch("touch_move", 60.0, 22.0),
            frame(),
            touch_end(),
            frame(),
        ],
    );
    assert_passes(&result, &told);
    let opened: Vec<_> = told
        .sidebar
        .iter()
        .filter(|e| e.kind == SidebarEventKind::StateChanged && e.state == SidebarState::Expanded)
        .collect();
    assert_eq!(opened.len(), 1, "the drawer was asked for once: {}", told_text(&told));
}

#[test]
fn a_mouse_dragged_inward_from_the_rail_asks_for_the_drawer_once() {
    let (result, told) = run(
        "swipe_mouse",
        DESKTOP,
        DESKTOP_WINDOW,
        &[
            frame(),
            mouse("mouse_move", 5.0, 22.0),
            mouse("mouse_down", 5.0, 22.0),
            frame(),
            mouse("mouse_move", 15.0, 22.0),
            frame(),
            mouse("mouse_move", 35.0, 22.0),
            frame(),
            mouse("mouse_move", 120.0, 22.0),
            frame(),
            mouse("mouse_up", 120.0, 22.0),
            frame(),
        ],
    );
    assert_passes(&result, &told);
    let opened = told
        .sidebar
        .iter()
        .filter(|e| e.kind == SidebarEventKind::StateChanged && e.state == SidebarState::Expanded)
        .count();
    assert_eq!(opened, 1, "the drawer was asked for once: {}", told_text(&told));
}

// ---- the phone's drawer ----

#[test]
fn a_tap_on_what_is_left_of_the_pushed_view_closes_the_drawer() {
    // 411 px wide: the drawer is 76 % of it, 312 px; the main view is pushed to x 312 and its last 99 px are still in the window:
    // the catcher over them takes the tap and asks for the rail.
    let (result, told) = run(
        "drawer_catcher",
        (FormFactor::Phone, SidebarState::Expanded),
        (411, 700),
        &[
            frame(),
            serde_json::json!({ "op": "assert_exists", "selector": ".__azul-native-app-frame-catcher" }),
            layout_is(".__azul-native-sidebar-expanded", "width", 312.36),
            mouse("mouse_move", 360.0, 300.0),
            mouse("mouse_down", 360.0, 300.0),
            frame(),
            mouse("mouse_up", 360.0, 300.0),
            frame(),
        ],
    );
    assert_passes(&result, &told);
    let asked: Vec<_> = told
        .sidebar
        .iter()
        .filter(|e| e.kind == SidebarEventKind::StateChanged)
        .map(|e| e.state)
        .collect();
    assert_eq!(asked, vec![SidebarState::Rail], "{}", told_text(&told));
}

#[test]
fn a_tap_on_the_drawer_itself_is_not_the_catchers() {
    let (result, told) = run(
        "drawer_inside",
        (FormFactor::Phone, SidebarState::Expanded),
        (411, 700),
        &[frame(), mouse("mouse_move", 150.0, 600.0), mouse("mouse_down", 150.0, 600.0), frame(), mouse("mouse_up", 150.0, 600.0), frame()],
    );
    assert_passes(&result, &told);
    assert!(
        told.sidebar.iter().all(|e| e.kind != SidebarEventKind::StateChanged),
        "a tap in the empty drawer closes nothing: {}",
        told_text(&told)
    );
}

// ---- the Preview: the right dock's border and the bottom pane's grip ----

#[test]
fn the_right_docks_border_dragged_by_the_mouse_resizes_the_pane() {
    // Rail 18, main from x 18; the pane is 320 px wide at the right: its border is at x 680. Down on it (x 682), 100 px to the left in
    // two moves, up: the pane is 420 px wide, the app told it settled there.
    let (result, told) = run(
        "dock_drag",
        DESKTOP,
        DESKTOP_WINDOW,
        &[
            frame(),
            layout_is(".__azul-native-preview-pane", "width", 320.0),
            mouse("mouse_move", 682.0, 300.0),
            mouse("mouse_down", 682.0, 300.0),
            frame(),
            mouse("mouse_move", 632.0, 300.0),
            frame(),
            mouse("mouse_move", 582.0, 300.0),
            frame(),
            layout_is(".__azul-native-preview-pane", "width", 420.0),
            mouse("mouse_up", 582.0, 300.0),
            frame(),
            frame(),
            layout_is(".__azul-native-preview-pane", "width", 420.0),
        ],
    );
    assert_passes(&result, &told);
    let last = told.preview.last().copied().expect("the app was told");
    assert_eq!(last.kind, PreviewEventKind::Settled, "{}", told_text(&told));
    assert!(near(last.size, 420.0), "{}", told_text(&told));
    assert!(told.preview.iter().any(|e| e.kind == PreviewEventKind::Resized), "steps were reported: {}", told_text(&told));
}

#[test]
fn a_press_on_the_right_docks_body_is_not_the_borders() {
    let (result, told) = run(
        "dock_body",
        DESKTOP,
        DESKTOP_WINDOW,
        &[
            frame(),
            mouse("mouse_move", 300.0, 300.0),
            mouse("mouse_down", 300.0, 300.0),
            frame(),
            mouse("mouse_move", 200.0, 300.0),
            frame(),
            mouse("mouse_up", 200.0, 300.0),
            frame(),
            layout_is(".__azul-native-preview-pane", "width", 320.0),
        ],
    );
    assert_passes(&result, &told);
    assert!(told.preview.is_empty(), "nothing was reported: {}", told_text(&told));
}

#[test]
fn the_bottom_panes_grip_pulled_up_by_a_finger_settles_where_it_was_left() {
    // 400 x 800 window, header 40 px: the Preview fills the rest (760 px); the pane is 130 px at its peek, its top edge at y 800 - 130 =
    // 670, the grip's row the first 28 px: a finger down at y 684 and 100 px up, lifted after a rest: 230 px (between the peek and the
    // half detent, it stays where it was left).
    let (result, told) = run(
        "pane_drag",
        PHONE,
        PHONE_WINDOW,
        &[
            frame(),
            layout_is(".__azul-native-preview-pane", "height", 130.0),
            touch("touch_start", 200.0, 684.0),
            frame(),
            touch("touch_move", 200.0, 664.0),
            frame(),
            touch("touch_move", 200.0, 624.0),
            frame(),
            touch("touch_move", 200.0, 584.0),
            frame(),
            tick(200),
            touch_end(),
            frame(),
            frame(),
            layout_is(".__azul-native-preview-pane", "height", 230.0),
        ],
    );
    assert_passes(&result, &told);
    let last = told.preview.last().copied().expect("the app was told");
    assert_eq!(last.kind, PreviewEventKind::Settled, "{}", told_text(&told));
    assert!(near(last.size, 230.0), "{}", told_text(&told));
}

#[test]
fn a_tap_on_the_bottom_panes_grip_goes_from_the_peek_to_the_half_and_back() {
    // The half of the 760 px the Preview has is 380 px.
    let (result, told) = run(
        "pane_tap",
        PHONE,
        PHONE_WINDOW,
        &[
            frame(),
            touch("touch_start", 200.0, 684.0),
            frame(),
            touch_end(),
            frame(),
            frame(),
            layout_is(".__azul-native-preview-pane", "height", 380.0),
            touch("touch_start", 200.0, 434.0),
            frame(),
            touch_end(),
            frame(),
            frame(),
            layout_is(".__azul-native-preview-pane", "height", 130.0),
        ],
    );
    assert_passes(&result, &told);
    let sizes: Vec<f32> = told
        .preview
        .iter()
        .filter(|e| e.kind == PreviewEventKind::Settled)
        .map(|e| e.size)
        .collect();
    assert!(sizes.len() == 2 && near(sizes[0], 380.0) && near(sizes[1], 130.0), "{}", told_text(&told));
}

#[test]
fn the_bottom_panes_grip_dragged_by_the_mouse_follows_it_past_the_pane() {
    // A desktop window shown as a phone: the mouse is captured at the press, so it may run ahead of the pane.
    let (result, told) = run(
        "pane_mouse",
        PHONE,
        PHONE_WINDOW,
        &[
            frame(),
            mouse("mouse_move", 200.0, 684.0),
            mouse("mouse_down", 200.0, 684.0),
            frame(),
            mouse("mouse_move", 200.0, 640.0),
            frame(),
            mouse("mouse_move", 200.0, 584.0),
            frame(),
            layout_is(".__azul-native-preview-pane", "height", 230.0),
            tick(200),
            mouse("mouse_up", 200.0, 584.0),
            frame(),
            frame(),
            layout_is(".__azul-native-preview-pane", "height", 230.0),
        ],
    );
    assert_passes(&result, &told);
}

// ---- the location block's field ----

/// The field takes the keyboard: the wrapper's mount does it for an app that opens the field by a rebuild (the pen's click), the
/// initial document of this harness has no such rebuild, so the scenario puts the focus where the mount would.
fn focus_field() -> Vec<serde_json::Value> {
    vec![
        frame(),
        frame(),
        serde_json::json!({ "op": "focus_node", "selector": ".__azul-native-text-input-container" }),
        frame(),
    ]
}

fn type_key(key: &str) -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({ "op": "key_down", "key": key, "text": key }),
        serde_json::json!({ "op": "key_up", "key": key }),
        frame(),
        frame(),
    ]
}

fn press(key: &str) -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({ "op": "key_down", "key": key }),
        serde_json::json!({ "op": "key_up", "key": key }),
        frame(),
        frame(),
    ]
}

fn location_kinds(told: &Told) -> Vec<(LocationEventKind, String)> {
    told.location.iter().map(|e| (e.kind, e.text.as_str().to_string())).collect()
}

#[test]
fn a_field_that_opens_empty_takes_the_first_key_as_the_text() {
    // A key is what the user typed, the list below follows it.
    let mut steps = focus_field();
    steps.extend(type_key("x"));
    let (result, told) = run_page("field_empty", (600, 120), &steps, |t| location_page(t, true));
    assert_passes(&result, &told);
    assert_eq!(location_kinds(&told), vec![(LocationEventKind::EditChanged, "x".to_string())], "{}", told_text(&told));
}

#[test]
fn a_field_that_opens_with_the_name_appends_the_first_key_to_it() {
    // The default: the name is in the field, the caret behind it (a rename).
    let mut steps = focus_field();
    steps.extend(type_key("x"));
    let (result, told) = run_page("field_named", (600, 120), &steps, |t| location_page(t, false));
    assert_passes(&result, &told);
    assert_eq!(location_kinds(&told), vec![(LocationEventKind::EditChanged, "Fontsx".to_string())], "{}", told_text(&told));
}

#[test]
fn enter_commits_what_was_typed_and_on_an_empty_field_it_gives_the_edit_up() {
    let mut typed = focus_field();
    typed.extend(type_key("x"));
    typed.extend(press("Return"));
    let (result, told) = run_page("field_enter", (600, 120), &typed, |t| location_page(t, true));
    assert_passes(&result, &told);
    assert_eq!(
        location_kinds(&told),
        vec![(LocationEventKind::EditChanged, "x".to_string()), (LocationEventKind::EditCommitted, "x".to_string())],
        "{}",
        told_text(&told)
    );

    let mut empty = focus_field();
    empty.extend(press("Return"));
    let (result, told) = run_page("field_enter_empty", (600, 120), &empty, |t| location_page(t, true));
    assert_passes(&result, &told);
    assert_eq!(location_kinds(&told), vec![(LocationEventKind::EditCancelled, String::new())], "{}", told_text(&told));
}

#[test]
fn escape_gives_the_edit_up() {
    let mut steps = focus_field();
    steps.extend(press("Escape"));
    let (result, told) = run_page("field_escape", (600, 120), &steps, |t| location_page(t, true));
    assert_passes(&result, &told);
    assert_eq!(location_kinds(&told).first().map(|k| k.0), Some(LocationEventKind::EditCancelled), "{}", told_text(&told));
}

// ---- DIAGNOSTIC (temporary): what the engine says about the slop and the field ----

fn responses(result: &E2eTestResult) -> String {
    result
        .steps
        .iter()
        .map(|s| format!("step {} {} [{}] error={:?} response={}", s.step_index, s.op, s.status, s.error, s.response.as_ref().map(ToString::to_string).unwrap_or_default()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn diag_slop() {
    let steps = vec![
        frame(),
        serde_json::json!({ "op": "get_node_layout", "selector": ".__azul-native-sidebar-slop" }),
        serde_json::json!({ "op": "hit_test", "x": 18.0, "y": 19.0 }),
        serde_json::json!({ "op": "hit_test", "x": 8.0, "y": 19.0 }),
        serde_json::json!({ "op": "hit_test", "x": 30.0, "y": 19.0 }),
        serde_json::json!({ "op": "hit_test", "x": 48.0, "y": 19.0 }),
        serde_json::json!({ "op": "click", "selector": ".__azul-native-sidebar-slop" }),
        frame(),
        serde_json::json!({ "op": "get_cursor_state" }),
    ];
    let (result, told) = run("diag_slop", DESKTOP, DESKTOP_WINDOW, &steps);
    panic!("DIAG slop\n{}\n{}", responses(&result), told_text(&told));
}

fn diag_click_at(x: f32) -> String {
    let steps = vec![
        frame(),
        mouse("mouse_move", x, 19.0),
        frame(),
        mouse("mouse_down", x, 19.0),
        frame(),
        mouse("mouse_up", x, 19.0),
        frame(),
        serde_json::json!({ "op": "hit_test", "x": x, "y": 19.0 }),
    ];
    let (result, told) = run("diag_click", DESKTOP, DESKTOP_WINDOW, &steps);
    format!("x={x}: {}\n{}", responses(&result), told_text(&told))
}

#[test]
fn diag_slop_clicks() {
    panic!("DIAG clicks\n{}\n{}\n{}", diag_click_at(8.0), diag_click_at(18.0), diag_click_at(30.0));
}

/// A plain click handler of the diagnostic pages.
extern "C" fn plain_click(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut told) = data.downcast_mut::<Told>() {
        told.plain += 1;
    }
    Update::DoNothing
}

/// The tooltip handlers of a rail button.
extern "C" fn tip_show(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.show_tooltip(AzString::from("tip"));
    Update::DoNothing
}

extern "C" fn tip_hide(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.hide_tooltip();
    Update::DoNothing
}

extern "C" fn nothing(_data: RefAny, _info: CallbackInfo) -> Update {
    Update::DoNothing
}

fn cb(filter: azul_core::dom::EventFilter, data: &RefAny, f: extern "C" fn(RefAny, CallbackInfo) -> Update) -> azul_core::callbacks::CoreCallbackData {
    use azul_core::{callbacks::{CoreCallback, CoreCallbackData}, refany::OptionRefAny};
    CoreCallbackData { event: filter, callback: CoreCallback { cb: f as usize, ctx: OptionRefAny::None }, refany: data.clone() }
}

/// A face with a transparent child that reaches out of it (the rail button's slop), the click on the face only. `flags` switch the
/// ingredients of the real rail on: 1 the face's look (flex, radius, :hover / :active / :focus-visible), 2 a tab stop and a name,
/// 4 the tooltip handlers (enter, long press, leave), 8 the rail root (18 px, z-index 6, overflow visible, the swipe handlers on it,
/// the group inside it 36 px and scrolling), 16 a main view beside it that clips, 32 the rail root a `nav`, 64 the group named as an
/// outline, 128 an icon beside the slop in the face, 256 the root's width animation, 512 the group's flex-basis, min-height and
/// scrollbar-width.
fn overhang_page(told: &RefAny, flags: u32) -> StyledDom {
    use azul_core::{
        a11y::{AccessibilityInfo, AccessibilityRole},
        dom::{EventFilter, HoverEventFilter, TabIndex},
        events::WindowEventFilter,
    };
    let slop = Dom::create_div()
        .with_css("position: absolute; left: -1px; top: -3px; width: 36px; height: 30px; z-index: 1; cursor: pointer;");
    let mut callbacks = vec![cb(EventFilter::Hover(HoverEventFilter::Click), told, plain_click)];
    if flags & 4 != 0 {
        callbacks.push(cb(EventFilter::Hover(HoverEventFilter::MouseEnter), told, tip_show));
        callbacks.push(cb(EventFilter::Hover(HoverEventFilter::LongPress), told, tip_show));
        callbacks.push(cb(EventFilter::Hover(HoverEventFilter::MouseLeave), told, tip_hide));
    }
    let look = if flags & 1 != 0 {
        "display: flex; align-items: center; justify-content: center; box-sizing: border-box; flex-shrink: 0; border-radius: 6px; \
         :hover { background: rgba(0, 0, 0, 0.1); } :active { background: rgba(0, 0, 0, 0.2); } \
         :focus-visible { box-shadow: inset 0px 0px 0px 2px #4a8be8; }"
    } else {
        ""
    };
    let mut face = Dom::create_div()
        .with_css(&format!("position: relative; width: 16px; height: 24px; margin: 3px 0px 3px 1px; cursor: pointer; {look}"))
        .with_callbacks(callbacks.into());
    if flags & 128 != 0 {
        face = face.with_child(
            Dom::create_icon(AzString::from("computer"))
                .with_css("font-size: 13px; width: 15px; flex-shrink: 0; text-align: center; color: #555;"),
        );
    }
    let mut face = face.with_child(slop);
    if flags & 2 != 0 {
        face = face
            .with_tab_index(TabIndex::Auto)
            .with_accessibility_info(AccessibilityInfo::named("Computer", AccessibilityRole::PushButton));
    }
    let group_css = if flags & 8 != 0 {
        "display: flex; flex-direction: column; align-items: flex-start; flex-grow: 1; width: 36px; overflow-y: auto; overflow-x: hidden; padding: 4px 0px;"
    } else {
        "display: flex; flex-direction: column; width: 36px; height: 200px; padding: 4px 0px;"
    };
    let mut group = Dom::create_div().with_class(AzString::from("diag-group")).with_css(group_css).with_child(face);
    if flags & 512 != 0 {
        group = group.with_css("flex-shrink: 1; flex-basis: 0px; min-height: 0px; scrollbar-width: none;");
    }
    if flags & 1024 != 0 {
        group = group.with_css("flex-shrink: 1; flex-basis: 0px; min-height: 0px;");
    }
    if flags & 2048 != 0 {
        group = group.with_css("scrollbar-width: none;");
    }
    if flags & 4096 != 0 {
        group = group.with_css("flex-basis: 0px;");
    }
    if flags & 8192 != 0 {
        group = group.with_css("min-height: 0px;");
    }
    if flags & 16384 != 0 {
        group = group.with_css("flex-shrink: 1;");
    }
    if flags & 64 != 0 {
        group = group.with_accessibility_info(AccessibilityInfo::named("Places", AccessibilityRole::Outline));
    }
    let rail = if flags & 8 != 0 {
        let swipe = vec![
            cb(EventFilter::Hover(HoverEventFilter::MouseDown), told, nothing),
            cb(EventFilter::Hover(HoverEventFilter::TouchStart), told, nothing),
            cb(EventFilter::Window(WindowEventFilter::MouseMove), told, nothing),
            cb(EventFilter::Window(WindowEventFilter::TouchMove), told, nothing),
            cb(EventFilter::Window(WindowEventFilter::MouseUp), told, nothing),
            cb(EventFilter::Window(WindowEventFilter::TouchEnd), told, nothing),
        ];
        let root = if flags & 32 != 0 { Dom::create_nav() } else { Dom::create_div() };
        let animation = if flags & 256 != 0 { "animation: width 200ms ease-out;" } else { "" };
        root.with_css(&format!("display: flex; flex-direction: column; flex-shrink: 0; flex-grow: 0; width: 18px; height: 100%; box-sizing: border-box; overflow: visible; position: relative; z-index: 6; user-select: none; border-right: 1px solid #888; {animation}"))
            .with_callbacks(swipe.into())
            .with_child(group)
    } else {
        group
    };
    let mut row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; position: relative; width: 300px; height: 300px;")
        .with_child(rail);
    if flags & 16 != 0 {
        row = row.with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex-grow: 1; height: 100%; position: relative; overflow: hidden;")
                .with_child(Dom::create_div().with_css("height: 40px;")),
        );
    }
    let mut dom = Dom::create_body().with_child(row);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 300px; height: 300px; }");
    StyledDom::create(&mut dom, css)
}

fn diag_overhang(flags: u32, x: f32) -> (u32, String) {
    let steps = vec![
        frame(),
        mouse("mouse_move", x, 19.0),
        frame(),
        mouse("mouse_down", x, 19.0),
        frame(),
        mouse("mouse_up", x, 19.0),
        frame(),
        serde_json::json!({ "op": "get_node_layout", "selector": ".diag-group" }),
    ];
    let (result, told) = run_page("diag_overhang", (300, 300), &steps, |t| overhang_page(t, flags));
    let group = result.steps.last().and_then(|s| s.response.as_ref()).map(ToString::to_string).unwrap_or_default();
    (told.plain, group)
}

/// The real rail in pages of growing completeness: 1 the sidebar alone in a row, 2 beside a plain main view, 3 in an `AppFrame`, 4
/// in an `AppFrame` with the Preview.
fn rail_page(told: &RefAny, variant: u32) -> StyledDom {
    let mut section = SidebarSection::create(AzString::from("Drives"))
        .with_row(SidebarRow::create(AzString::from("This computer")).with_icon(AzString::from("computer")).with_tag(1))
        .with_row(SidebarRow::create(AzString::from("Azul Drive")).with_icon(AzString::from("cloud")).with_tag(2));
    // variants 7 to 9 have twelve more rows than a 200 px window holds
    if (7..=9).contains(&variant) {
        for i in 0..12usize {
            section = section.with_row(SidebarRow::create(AzString::from(format!("Row {i}"))).with_icon(AzString::from("folder")).with_tag(10 + i));
        }
    }
    let sidebar = Sidebar::create()
        .with_section(section)
        .with_label(AzString::from("Places"))
        .with_state(SidebarState::Rail)
        .with_form(FormFactor::Desktop)
        .with_on_event(told.clone(), sidebar_record as SidebarOnEventCallbackType);
    // variants 5 and 6: the real rail whose nav group (the first child) has a property overridden
    let for_override = sidebar.clone();
    let sidebar_dom = move |css: &str| {
        let mut dom = for_override.clone().dom();
        if let Some(group) = dom.children.as_mut().first_mut() {
            group.root.set_css(css);
        }
        dom
    };
    let content = match variant {
        7 => Dom::create_div()
            .with_css("display: flex; flex-direction: row; width: 300px; height: 200px;")
            .with_child(sidebar_dom("flex-basis: auto;")),
        8 => Dom::create_div()
            .with_css("display: flex; flex-direction: row; width: 300px; height: 200px;")
            .with_child(sidebar_dom("min-height: auto;")),
        9 => Dom::create_div()
            .with_css("display: flex; flex-direction: row; width: 300px; height: 200px;")
            .with_child(sidebar_dom("")),
        5 => Dom::create_div()
            .with_css("display: flex; flex-direction: row; width: 300px; height: 300px;")
            .with_child(sidebar_dom("scrollbar-width: auto;")),
        6 => Dom::create_div()
            .with_css("display: flex; flex-direction: row; width: 300px; height: 300px;")
            .with_child(sidebar_dom("flex-basis: auto; min-height: auto; flex-shrink: 1;")),
        1 => Dom::create_div()
            .with_css("display: flex; flex-direction: row; width: 300px; height: 300px;")
            .with_child(sidebar.dom()),
        2 => Dom::create_div()
            .with_css("display: flex; flex-direction: row; width: 300px; height: 300px;")
            .with_child(sidebar.dom())
            .with_child(Dom::create_div().with_css("flex-grow: 1; height: 100%;")),
        3 => AppFrame::create(Dom::create_div().with_css("height: 40px;"), Dom::create_div())
            .with_sidebar(sidebar)
            .with_form(FormFactor::Desktop)
            .dom(),
        _ => AppFrame::create(Dom::create_div().with_css("height: 40px;"), Dom::create_div())
            .with_sidebar(sidebar)
            .with_preview(Preview::create(Dom::create_div(), Dom::create_div().with_css("height: 900px;")))
            .with_form(FormFactor::Desktop)
            .dom(),
    };
    let root = Dom::create_div()
        .with_css("position: relative; width: 300px; height: 300px;")
        .with_child(content);
    let mut dom = Dom::create_body().with_child(root);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 300px; height: 300px; }");
    StyledDom::create(&mut dom, css)
}

#[test]
fn diag_rail_pages() {
    let mut out = String::new();
    for (variant, settle) in [(1u32, false), (7, false), (8, false), (9, false)] {
        let counts: Vec<String> = [8.0f32, 18.0, 30.0]
            .iter()
            .map(|x| {
                let mut steps = vec![frame()];
                if settle {
                    steps.push(tick(500));
                    steps.push(serde_json::json!({ "op": "wait_settled", "timeout_ms": 3000 }));
                    steps.push(frame());
                }
                steps.extend([mouse("mouse_move", *x, 19.0), frame(), mouse("mouse_down", *x, 19.0), frame(), mouse("mouse_up", *x, 19.0), frame()]);
                for selector in [".__azul-native-sidebar-list", ".__azul-native-sidebar-slop", ".__azul-native-sidebar-toggle"] {
                    steps.push(serde_json::json!({ "op": "get_node_layout", "selector": selector }));
                }
                let (result, told) = run_page("diag_rail", (300, 300), &steps, |t| rail_page(t, variant));
                let tail: Vec<String> = result
                    .steps
                    .iter()
                    .rev()
                    .take(3)
                    .rev()
                    .map(|s| s.response.as_ref().map(ToString::to_string).unwrap_or_default())
                    .collect();
                format!(
                    "x={x}: {}\n    list {}\n    slop {}\n    toggle {}",
                    told.sidebar.iter().filter(|e| e.kind == SidebarEventKind::RowClicked).count(),
                    tail.first().cloned().unwrap_or_default(),
                    tail.get(1).cloned().unwrap_or_default(),
                    tail.get(2).cloned().unwrap_or_default()
                )
            })
            .collect();
        out.push_str(&format!("variant {variant} settle={settle}: {}\n", counts.join("\n  ")));
    }
    panic!("DIAG rail pages\n{out}");
}

#[test]
fn diag_overhang_clicks() {
    let mut out = String::new();
    for flags in [8u32, 8 | 4096, 8 | 8192, 8 | 16384, 8 | 1024] {
        let mut group = String::new();
        let counts: Vec<String> = [8.0, 18.0, 30.0]
            .iter()
            .map(|x| {
                let (n, g) = diag_overhang(flags, *x);
                group = g;
                format!("x={x}: {n}")
            })
            .collect();
        out.push_str(&format!("flags={flags:2}: {}\n    group {group}\n", counts.join("  ")));
    }
    panic!("DIAG overhang\n{out}");
}

#[test]
fn diag_field() {
    let steps = vec![
        frame(),
        frame(),
        serde_json::json!({ "op": "get_focus_state" }),
        serde_json::json!({ "op": "focus_node", "selector": ".__azul-native-text-input-container" }),
        frame(),
        serde_json::json!({ "op": "get_focus_state" }),
        serde_json::json!({ "op": "key_down", "key": "x", "text": "x" }),
        serde_json::json!({ "op": "key_up", "key": "x" }),
        frame(),
        serde_json::json!({ "op": "get_focus_state" }),
        serde_json::json!({ "op": "get_node_layout", "selector": ".__azul-native-location-edit" }),
    ];
    let (result, told) = run_page("diag_field", (600, 120), &steps, |t| location_page(t, true));
    panic!("DIAG field\n{}\n{}", responses(&result), told_text(&told));
}
