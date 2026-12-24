//! The sidebar family under a pointer and a finger, through the REAL dispatcher on a headless window: the press in the rail's hit
//! slop, the swipe inward that opens the drawer, the tap on what is left of a pushed view, and the Preview's border and grip
//! dragged by the mouse and by a finger. The coordinates are exact (the family is the whole window: no scrolled page between the
//! layout and the pointer), and every step that moves a box asserts what the layout shows.
//!
//! The scenarios of `apps/widgets/e2e/sidebar.json` drive the same widgets inside a long scrolled page, where a pointer
//! op needs window coordinates that the page's scroll offset decides; what a drag, a swipe and a press are, is decided here.
//!
//! The pages: a 1000 x 600 desktop window with the rail at the left (18 px) and the Preview docked at the right (320 px), a 400 x
//! 800 phone window with the Preview's bottom pane (212 px at its peek) and a 411 x 700 phone window with the drawer open.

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
            Sidebar, SidebarEvent, SidebarEventKind, SidebarOnEventCallbackType, SidebarQuickAction, SidebarRow,
            SidebarSection,
        },
        sidebar_layout::{FormFactor, SidebarState},
        text_input::TextInput,
    },
};

/// What the app was told, in order.
#[derive(Default, Clone)]
struct Told {
    sidebar: Vec<SidebarEvent>,
    preview: Vec<PreviewEvent>,
    location: Vec<LocationEvent>,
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
    page_of(told, form, state, (width, height), 0, None)
}

/// [`page`] with `extra_rows` more rows than the two of the usual page (the rail shows each as a button) and a `header` in the
/// sidebar's slot above the rows.
fn page_of(
    told: &RefAny,
    form: FormFactor,
    state: SidebarState,
    size: (f32, f32),
    extra_rows: usize,
    header: Option<Dom>,
) -> StyledDom {
    page_full(told, form, state, size, (extra_rows, 0), header)
}

/// [`page_of`] with `tools` quick-access buttons in the sidebar (`rows` is the number of extra rows).
fn page_full(
    told: &RefAny,
    form: FormFactor,
    state: SidebarState,
    (width, height): (f32, f32),
    (extra_rows, tools): (usize, usize),
    header: Option<Dom>,
) -> StyledDom {
    let mut drives = SidebarSection::create(AzString::from("Drives"))
        .with_row(SidebarRow::create(AzString::from("This computer")).with_icon(AzString::from("computer")).with_tag(1))
        .with_row(SidebarRow::create(AzString::from("Azul Drive")).with_icon(AzString::from("cloud")).with_tag(2));
    for i in 0..extra_rows {
        drives = drives.with_row(SidebarRow::create(AzString::from(format!("Row {i}"))).with_icon(AzString::from("folder")).with_tag(10 + i));
    }
    let mut sidebar = Sidebar::create()
        .with_section(drives)
        .with_label(AzString::from("Places"))
        .with_state(state)
        .with_form(form)
        .with_on_event(told.clone(), sidebar_record as SidebarOnEventCallbackType);
    for i in 0..tools {
        sidebar = sidebar.with_quick_action(
            SidebarQuickAction::create(AzString::from(format!("Tool {i}")), AzString::from("star")).with_tag(100 + i),
        );
    }
    let sidebar = if form == FormFactor::Phone { sidebar.with_frame_width(width) } else { sidebar };
    let sidebar = match header {
        Some(header) => sidebar.with_header(header),
        None => sidebar,
    };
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
/// 800 px over the bar at the foot, which is 56 px high.
const PHONE_WINDOW: (u16, u16) = (400, 856);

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
fn a_phones_bar_stands_at_the_foot_of_the_window_and_a_finger_hits_its_slots() {
    for width in [360_u16, 390, 412] {
        let (result, told) = run(
            "phone_bar",
            PHONE,
            (width, 800),
            &[
                frame(),
                layout_is(".__azul-native-sidebar-bar", "width", f64::from(width)),
                layout_is(".__azul-native-app-frame-body", "width", f64::from(width)),
                serde_json::json!({ "op": "assert_exists", "selector": ".__azul-native-sidebar-bar-word" }),
                serde_json::json!({ "op": "click", "selector": ".__azul-native-sidebar-button" }),
                frame(),
                serde_json::json!({ "op": "click", "selector": ".__azul-native-sidebar-toggle" }),
                frame(),
            ],
        );
        assert_passes(&result, &told);
        let kinds: Vec<_> = told.sidebar.iter().map(|e| (e.kind, e.state, e.tag)).collect();
        assert_eq!(
            kinds,
            [
                (SidebarEventKind::RowClicked, SidebarState::Rail, 1),
                (SidebarEventKind::StateChanged, SidebarState::Expanded, 0)
            ],
            "{width}: {}",
            told_text(&told)
        );
    }
}

#[test]
fn a_finger_swiping_inward_from_a_phones_edge_asks_for_the_drawer_and_one_in_the_middle_does_not() {
    for (from, asked) in [(8.0_f32, 1), (200.0, 0)] {
        let (result, told) = run(
            "phone_edge_swipe",
            PHONE,
            PHONE_WINDOW,
            &[
                frame(),
                touch("touch_start", from, 300.0),
                frame(),
                touch("touch_move", from + 20.0, 300.0),
                frame(),
                touch("touch_move", from + 45.0, 300.0),
                frame(),
                touch_end(),
                frame(),
            ],
        );
        assert_passes(&result, &told);
        let opened = told.sidebar.iter().filter(|e| e.kind == SidebarEventKind::StateChanged).count();
        assert_eq!(opened, asked, "from {from}: {}", told_text(&told));
    }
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
    // 400 x 800 above the bar, header 40 px: the Preview fills the rest (760 px); the pane is 212 px at its peek, its top edge at y 800 - 212 =
    // 588, the grip's row the first 48 px: a finger down at y 602 and 100 px up, lifted after a rest: 312 px (between the peek and the
    // half detent, it stays where it was left).
    let (result, told) = run(
        "pane_drag",
        PHONE,
        PHONE_WINDOW,
        &[
            frame(),
            layout_is(".__azul-native-preview-pane", "height", 212.0),
            touch("touch_start", 200.0, 602.0),
            frame(),
            touch("touch_move", 200.0, 582.0),
            frame(),
            touch("touch_move", 200.0, 542.0),
            frame(),
            touch("touch_move", 200.0, 502.0),
            frame(),
            tick(200),
            touch_end(),
            frame(),
            frame(),
            layout_is(".__azul-native-preview-pane", "height", 312.0),
        ],
    );
    assert_passes(&result, &told);
    let last = told.preview.last().copied().expect("the app was told");
    assert_eq!(last.kind, PreviewEventKind::Settled, "{}", told_text(&told));
    assert!(near(last.size, 312.0), "{}", told_text(&told));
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
            touch("touch_start", 200.0, 602.0),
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
            layout_is(".__azul-native-preview-pane", "height", 212.0),
        ],
    );
    assert_passes(&result, &told);
    let sizes: Vec<f32> = told
        .preview
        .iter()
        .filter(|e| e.kind == PreviewEventKind::Settled)
        .map(|e| e.size)
        .collect();
    assert!(sizes.len() == 2 && near(sizes[0], 380.0) && near(sizes[1], 212.0), "{}", told_text(&told));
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
            mouse("mouse_move", 200.0, 602.0),
            mouse("mouse_down", 200.0, 602.0),
            frame(),
            mouse("mouse_move", 200.0, 560.0),
            frame(),
            mouse("mouse_move", 200.0, 502.0),
            frame(),
            layout_is(".__azul-native-preview-pane", "height", 312.0),
            tick(200),
            mouse("mouse_up", 200.0, 502.0),
            frame(),
            frame(),
            layout_is(".__azul-native-preview-pane", "height", 312.0),
        ],
    );
    assert_passes(&result, &told);
}

// ---- Escape and BACK ----

/// The states the app was asked for by `StateChanged` events, in order.
fn asked_states(told: &Told) -> Vec<SidebarState> {
    told.sidebar.iter().filter(|e| e.kind == SidebarEventKind::StateChanged).map(|e| e.state).collect()
}

#[test]
fn escape_closes_the_open_drawer_as_a_tap_on_the_catcher_does() {
    let mut steps = vec![frame()];
    steps.extend(press("Escape"));
    let (result, told) = run("drawer_escape", (FormFactor::Phone, SidebarState::Expanded), (411, 700), &steps);
    assert_passes(&result, &told);
    assert_eq!(asked_states(&told), vec![SidebarState::Rail], "{}", told_text(&told));
}

#[test]
fn escape_does_nothing_where_no_drawer_is_open() {
    for (name, form, state, window) in [
        ("rail_escape", FormFactor::Phone, SidebarState::Rail, (411, 700)),
        ("handle_escape", FormFactor::Phone, SidebarState::Handle, (411, 700)),
        ("desktop_escape", FormFactor::Desktop, SidebarState::Expanded, DESKTOP_WINDOW),
    ] {
        let mut steps = vec![frame()];
        steps.extend(press("Escape"));
        let (result, told) = run(name, (form, state), window, &steps);
        assert_passes(&result, &told);
        assert!(asked_states(&told).is_empty(), "{name}: {}", told_text(&told));
    }
}

#[test]
fn another_key_does_not_close_the_open_drawer() {
    let mut steps = vec![frame()];
    steps.extend(press("a"));
    steps.extend(press("Enter"));
    let (result, told) = run("drawer_other_keys", (FormFactor::Phone, SidebarState::Expanded), (411, 700), &steps);
    assert_passes(&result, &told);
    assert!(asked_states(&told).is_empty(), "{}", told_text(&told));
}

/// The drawer with a text field in its header: the field has the keyboard.
fn drawer_with(told: &RefAny, field: TextInput) -> StyledDom {
    let field = field.with_text(AzString::from("abc")).dom();
    page_of(told, FormFactor::Phone, SidebarState::Expanded, (411.0, 700.0), 0, Some(field))
}

fn drawer_with_a_field(told: &RefAny) -> StyledDom {
    drawer_with(told, TextInput::create())
}

fn drawer_with_a_search(told: &RefAny) -> StyledDom {
    drawer_with(told, TextInput::create_search())
}

/// Escape closes the drawer, whatever field in it has the keyboard; a search with words in it is emptied first.
#[test]
fn escape_closes_the_drawer_from_a_field_in_it_and_empties_a_search_first() {
    let closed: &[SidebarState] = &[SidebarState::Rail];
    let pages: [(&str, fn(&RefAny) -> StyledDom, usize, &[SidebarState]); 3] = [
        ("drawer_field_escape", drawer_with_a_field, 1, closed),
        ("drawer_search_escape_once", drawer_with_a_search, 1, &[]),
        ("drawer_search_escape_twice", drawer_with_a_search, 2, closed),
    ];
    for (name, page, times, asked) in pages {
        let mut steps = focus_field();
        (0..times).for_each(|_| steps.extend(press("Escape")));
        let (result, told) = run_page(name, (411, 700), &steps, page);
        assert_passes(&result, &told);
        assert_eq!(asked_states(&told), asked, "{name}: {}", told_text(&told));
    }
}

#[test]
fn the_expanded_sidebars_default_width_grows_with_the_text_size_and_keeps_the_pages_room() {
    // 15 rem: 240 px at the default size, 312 at 1.3, and at twice the size 480 would be 48 % of a 1000 px window: the cap of 45 % holds
    let steps = |scale: Option<f64>| {
        let mut steps = vec![frame()];
        if let Some(scale) = scale {
            steps.push(serde_json::json!({ "op": "set_system_accessibility", "text_scale": scale }));
            steps.push(frame());
            steps.push(serde_json::json!({ "op": "wait_settled", "timeout_ms": 3000 }));
        }
        steps.push(serde_json::json!({ "op": "get_node_layout", "selector": ".__azul-native-sidebar-expanded" }));
        steps
    };
    let width_at = |name: &str, scale: Option<f64>| {
        let steps = steps(scale);
        let last = steps.len() - 1;
        let (result, told) = run(name, (FormFactor::Desktop, SidebarState::Expanded), DESKTOP_WINDOW, &steps);
        assert_passes(&result, &told);
        laid_out_rect(&result, last).2
    };
    let normal = width_at("sidebar_width_1_0", None);
    let larger = width_at("sidebar_width_1_3", Some(1.3));
    let twice = width_at("sidebar_width_2_0", Some(2.0));
    assert!((normal - 240.0).abs() < 1.0, "the default size: {normal}");
    assert!((larger - 312.0).abs() < 2.0, "1.3 times the size: {larger}");
    assert!((twice - 450.0).abs() < 1.0, "twice the size, held at 45 % of the window: {twice}");
}

/// `(scroll_y, max_scroll_y)` of the scroll container `node_id` in the response of the `get_scroll_states` step `step`.
fn scroll_state_of(result: &E2eTestResult, step: usize, node_id: u64) -> (f64, f64) {
    let response = result.steps.get(step).and_then(|s| s.response.as_ref()).expect("the step has a response");
    let states = find(response, "scroll_states").and_then(serde_json::Value::as_array).expect("the response lists scroll states");
    let state = states
        .iter()
        .find(|s| s.get("node_id").and_then(serde_json::Value::as_u64) == Some(node_id))
        .unwrap_or_else(|| panic!("node {node_id} is no scroll container: {response}"));
    let number = |key: &str| state.get(key).and_then(serde_json::Value::as_f64).unwrap_or_else(|| panic!("no {key} in {state}"));
    (number("scroll_y"), number("max_scroll_y"))
}

#[test]
fn the_open_drawers_rows_scroll_when_the_text_size_makes_them_taller_than_the_window() {
    // 360 x 640 at twice the text size (AzMail's frame, 2026-12-02: the drawer's last rows were out of the picture): the list is a
    // scroll container with a range, and the last row can be scrolled into view
    let steps = [
        frame(),
        serde_json::json!({ "op": "set_system_accessibility", "text_scale": 2.0 }),
        frame(),
        serde_json::json!({ "op": "wait_settled", "timeout_ms": 3000 }),
        serde_json::json!({ "op": "get_node_layout", "selector": ".__azul-native-sidebar-list" }),
        serde_json::json!({ "op": "get_scroll_states" }),
        serde_json::json!({ "op": "scroll_into_view", "text": "Row 11", "block": "end", "behavior": "instant" }),
        frame(),
        serde_json::json!({ "op": "get_scroll_states" }),
    ];
    let (result, told) = run_page("drawer_text_scroll", (360, 640), &steps, |t| {
        page_of(t, FormFactor::Phone, SidebarState::Expanded, (360.0, 640.0), 12, None)
    });
    assert_passes(&result, &told);
    let list = result.steps[4].response.as_ref().and_then(|r| find(r, "node_id")).and_then(serde_json::Value::as_u64).expect("the list has a node id");
    let (before, range) = scroll_state_of(&result, 5, list);
    assert!(range > 1.0, "the rows outgrow the list, which scrolls: range {range}");
    assert!(before.abs() < 0.5, "the list starts at its top: {before}");
    let (after, _) = scroll_state_of(&result, 8, list);
    assert!(after > 1.0, "the last row was scrolled into view: offset {after} of {range}");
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

// ---- the rail's geometry ----

#[test]
fn a_click_near_the_slops_far_edge_is_the_buttons_too() {
    // the slop is 36 px wide from the window's edge: x 34 is its far end, 16 px past the face
    let (result, told) = run(
        "slop_far_edge",
        DESKTOP,
        DESKTOP_WINDOW,
        &[frame(), mouse("mouse_move", 34.0, 19.0), mouse("mouse_down", 34.0, 19.0), frame(), mouse("mouse_up", 34.0, 19.0), frame()],
    );
    assert_passes(&result, &told);
    let first = told.sidebar.first().copied().expect("the click at the slop's far edge reported a row");
    assert_eq!((first.kind, first.index, first.tag), (SidebarEventKind::RowClicked, 0, 1), "{}", told_text(&told));
}

/// The first `key` in `value`, at any depth.
fn find<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map.get(key).or_else(|| map.values().find_map(|v| find(v, key))),
        serde_json::Value::Array(items) => items.iter().find_map(|v| find(v, key)),
        _ => None,
    }
}

/// The laid-out box of the node of the `get_node_layout` step `step`: `(x, y, width, height)`. The page is not scrolled, so the
/// layout's coordinates are the window's (`screen_rect` exists only for a node that has a hit-test area of its own).
fn laid_out_rect(result: &E2eTestResult, step: usize) -> (f64, f64, f64, f64) {
    let response = result.steps.get(step).and_then(|s| s.response.as_ref()).expect("the step has a response");
    let rect = find(response, "rect").unwrap_or_else(|| panic!("the response of step {step} has no rect: {response}"));
    let number = |key: &str| rect.get(key).and_then(serde_json::Value::as_f64).unwrap_or_else(|| panic!("no {key} in {rect}"));
    (number("x"), number("y"), number("width"), number("height"))
}

#[test]
fn a_rail_with_more_buttons_than_the_window_holds_scrolls_and_keeps_its_foot_in_view() {
    // twelve more buttons than the 200 px window has room for: the navigation group takes what the foot leaves and scrolls, so the
    // toggle at the foot stays in the window and the group ends where it begins
    let steps = [
        frame(),
        serde_json::json!({ "op": "get_node_layout", "selector": ".__azul-native-sidebar-list" }),
        serde_json::json!({ "op": "get_node_layout", "selector": ".__azul-native-sidebar-toggle" }),
    ];
    let (result, told) = run_page("crowded_rail", (700, 200), &steps, |t| {
        page_of(t, FormFactor::Desktop, SidebarState::Rail, (700.0, 200.0), 12, None)
    });
    assert_passes(&result, &told);
    let (_, list_y, _, list_h) = laid_out_rect(&result, 1);
    let (_, toggle_y, _, toggle_h) = laid_out_rect(&result, 2);
    assert!(toggle_y + toggle_h <= 200.5, "the foot's toggle is in the window: y {toggle_y} + {toggle_h}");
    assert!(toggle_y >= 140.0, "the toggle sits at the window's foot, not pushed up: y {toggle_y}");
    assert!(list_y + list_h <= toggle_y + 0.5, "the navigation group ends where the foot begins: {list_y} + {list_h} against {toggle_y}");
    assert!(list_h > 40.0, "the group keeps room for buttons: {list_h}");
}

#[test]
fn a_rail_with_more_tools_than_the_window_holds_keeps_its_foot_in_view() {
    // twelve tools of 30 px in a low window (411 px of height): the strip takes what the foot leaves and scrolls
    // inside itself, so the toggle at the foot stays in the window and the strip ends where the foot begins
    let steps = [
        frame(),
        serde_json::json!({ "op": "get_node_layout", "selector": ".__azul-native-sidebar-quick" }),
        serde_json::json!({ "op": "get_node_layout", "selector": ".__azul-native-sidebar-toggle" }),
    ];
    let (result, told) = run_page("crowded_tools", (915, 411), &steps, |t| {
        page_full(t, FormFactor::Desktop, SidebarState::Rail, (915.0, 411.0), (0, 12), None)
    });
    assert_passes(&result, &told);
    let (_, quick_y, _, quick_h) = laid_out_rect(&result, 1);
    let (_, toggle_y, _, toggle_h) = laid_out_rect(&result, 2);
    assert!(toggle_y + toggle_h <= 411.5, "the foot's toggle is in the window: y {toggle_y} + {toggle_h}");
    assert!(toggle_y >= 411.0 - 80.0, "the toggle sits at the window's foot, not pushed up: y {toggle_y}");
    assert!(quick_y + quick_h <= toggle_y + 0.5, "the strip ends where the foot begins: {quick_y} + {quick_h} against {toggle_y}");
    assert!(quick_h > 40.0, "the strip keeps room for buttons: {quick_h}");
}

#[test]
fn a_rail_with_many_tools_keeps_room_for_two_navigation_buttons() {
    // the same low window, with navigation buttons too: the tools shrink first, the navigation keeps two slots of 30 px
    let steps = [
        frame(),
        serde_json::json!({ "op": "get_node_layout", "selector": ".__azul-native-sidebar-list" }),
        serde_json::json!({ "op": "get_node_layout", "selector": ".__azul-native-sidebar-toggle" }),
    ];
    let (result, told) = run_page("crowded_tools_and_rows", (915, 411), &steps, |t| {
        page_full(t, FormFactor::Desktop, SidebarState::Rail, (915.0, 411.0), (4, 12), None)
    });
    assert_passes(&result, &told);
    let (_, _, _, list_h) = laid_out_rect(&result, 1);
    let (_, toggle_y, _, toggle_h) = laid_out_rect(&result, 2);
    assert!(list_h >= 59.5, "the navigation keeps two slots: {list_h}");
    assert!(toggle_y + toggle_h <= 411.5, "the foot's toggle is in the window: y {toggle_y} + {toggle_h}");
}

// ---- the location block at compact height ----

/// The location block alone in a column of 600 px with no height of its own, built for a window of `w` x `h` dp that is, or is not,
/// a simulated phone (the build asks the size: `compact_height_build`).
fn compact_block_page(w: f32, h: f32, simulated_phone: bool) -> StyledDom {
    use crate::widgets::location_bar::{LocationBar, LocationCrumb};
    let _scope = azul_core::callbacks::WindowSizeScope::enter_for_window(
        azul_core::geom::LogicalSize::new(w, h),
        false,
        simulated_phone,
    );
    let bar = LocationBar::create(AzString::from("Fonts"))
        .with_parent(LocationCrumb::create(AzString::from("azul"), 1))
        .with_parent(LocationCrumb::create(AzString::from("assets"), 2))
        .with_editable(true)
        .with_form(FormFactor::Desktop);
    let root = Dom::create_div().with_css("position: relative; width: 600px;").with_child(bar.dom());
    let mut dom = Dom::create_body().with_child(root);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 600px; }");
    StyledDom::create(&mut dom, css)
}

#[test]
fn the_location_block_is_one_short_line_at_compact_height_and_two_lines_on_a_desktop() {
    use crate::widgets::location_bar::{LOCATION_CLASS, LOCATION_CRUMBS_CLASS, LOCATION_NAME_ROW_CLASS};
    let steps = [
        frame(),
        frame(),
        serde_json::json!({ "op": "get_node_layout", "selector": format!(".{LOCATION_CLASS}") }),
        serde_json::json!({ "op": "get_node_layout", "selector": format!(".{LOCATION_CRUMBS_CLASS}") }),
        serde_json::json!({ "op": "get_node_layout", "selector": format!(".{LOCATION_NAME_ROW_CLASS}") }),
    ];
    // 865 x 411 on a simulated phone: the trail and the name row side by side, the block under 72 dp
    let (result, told) = run_page("location_compact", (865, 411), &steps, |_| compact_block_page(865.0, 411.0, true));
    assert_passes(&result, &told);
    let (_, _, _, block_height) = laid_out_rect(&result, 2);
    let (_, trail_top, trail_width, trail_height) = laid_out_rect(&result, 3);
    let (name_left, name_top, _, name_height) = laid_out_rect(&result, 4);
    assert!(block_height < 72.0, "the block is under 72 dp: {block_height}");
    assert!(
        name_top < trail_top + trail_height,
        "the name row stands on the trail's line: trail {trail_top}..{}, name {name_top}",
        trail_top + trail_height
    );
    assert!(name_left > 0.0 && trail_width > 0.0 && name_height > 0.0, "both have a box");
    // 1280 x 800: the trail over the name, as before
    let (result, told) = run_page("location_desktop", (1280, 800), &steps, |_| compact_block_page(1280.0, 800.0, false));
    assert_passes(&result, &told);
    let (_, trail_top, _, trail_height) = laid_out_rect(&result, 3);
    let (_, name_top, _, _) = laid_out_rect(&result, 4);
    assert!(
        name_top >= trail_top + trail_height - 0.5,
        "the name stands under the trail: trail {trail_top}..{}, name {name_top}",
        trail_top + trail_height
    );
}
