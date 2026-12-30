//! A finger clicks. Wayland and X11 told the page that a finger touched it and pressed no button, so no button of an app could be
//! tapped there. The way of a finger is one function for every platform (`first_finger::contact`, and its two halves on Android and
//! iOS), and this file walks it with a page of real nodes: a tap is ONE click, a finger that scrolls, that the system takes away, or
//! that is not the first clicks nothing, and nothing stays hovered or pressed.

use std::sync::Mutex;

use azul_core::{
    dom::AttributeType,
    events::HoverEventFilter,
    geom::LogicalPosition,
    window::{CursorPosition, TouchPoint, TouchToolType, PRIMARY_POINTER_SEAT},
};

use super::*;

/// What the nodes of the page heard, in order.
#[derive(Debug, Clone, Default)]
struct Heard(Arc<Mutex<Vec<&'static str>>>);

impl Heard {
    fn all(&self) -> Vec<&'static str> {
        self.0
            .lock()
            .expect("no test panicked with the lock held")
            .clone()
    }

    fn count(&self, what: &str) -> usize {
        self.all().iter().filter(|heard| **heard == what).count()
    }
}

/// The data of one callback: it writes `what` into the page's list.
#[derive(Debug, Clone)]
struct Note {
    heard: Heard,
    what: &'static str,
}

extern "C" fn note(
    mut data: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    if let Some(note) = data.downcast_ref::<Note>() {
        note.heard
            .0
            .lock()
            .expect("no test panicked with the lock held")
            .push(note.what);
    }
    azul_core::callbacks::Update::DoNothing
}

/// A row 200 px wide and `height` px high that writes down what it hears.
fn row(
    class: &'static str,
    height: f32,
    heard: &Heard,
    on: &[(HoverEventFilter, &'static str)],
) -> Dom {
    use azul_core::{
        callbacks::{CoreCallback, CoreCallbackData},
        events::EventFilter,
        refany::OptionRefAny,
    };
    let callbacks: Vec<CoreCallbackData> = on
        .iter()
        .map(|&(event, what)| CoreCallbackData {
            event: EventFilter::Hover(event),
            callback: CoreCallback {
                cb: note as usize,
                ctx: OptionRefAny::None,
            },
            refany: RefAny::new(Note {
                heard: heard.clone(),
                what,
            }),
        })
        .collect();
    Dom::create_div()
        .with_class(class.into())
        .with_css(&format!("width: 200px; height: {height}px;"))
        .with_callbacks(callbacks.into())
}

/// `button` (0 to 40 px from the top), `other` (40 to 80), `card` (80 to 120, it can be dragged), `day` (120 to 280, a card can be
/// dropped on it).
extern "C" fn page(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let heard = data
        .downcast_ref::<Heard>()
        .map(|heard| (*heard).clone())
        .unwrap_or_default();
    Dom::create_body()
        .with_css("margin: 0;")
        .with_child(row(
            "button",
            40.0,
            &heard,
            &[
                (HoverEventFilter::MouseDown, "button pressed"),
                (HoverEventFilter::MouseUp, "button released"),
                (HoverEventFilter::Click, "button clicked"),
                (HoverEventFilter::DoubleClick, "button double-clicked"),
                (HoverEventFilter::TouchStart, "button touched"),
                (HoverEventFilter::TouchEnd, "button let go"),
            ],
        ))
        .with_child(row(
            "other",
            40.0,
            &heard,
            &[(HoverEventFilter::Click, "other clicked")],
        ))
        .with_child(
            row(
                "card",
                40.0,
                &heard,
                &[
                    (HoverEventFilter::DragStart, "card drag begins"),
                    (HoverEventFilter::DragEnd, "card drag ends"),
                    (HoverEventFilter::Click, "card clicked"),
                ],
            )
            .with_attribute(AttributeType::Draggable(true)),
        )
        .with_child(row(
            "day",
            160.0,
            &heard,
            &[
                (HoverEventFilter::Drop, "dropped on the day"),
                (HoverEventFilter::Click, "day clicked"),
            ],
        ))
}

const BUTTON: (f32, f32) = (50.0, 20.0);
const OTHER: (f32, f32) = (50.0, 60.0);
const CARD: (f32, f32) = (50.0, 100.0);
const DAY: (f32, f32) = (50.0, 200.0);

/// The page, laid out, on a clock that only the test moves.
fn settled_window() -> (Heard, HeadlessWindow) {
    azul_core::task::reset_test_clock();
    azul_core::task::freeze_test_clock();
    let heard = Heard::default();
    let state = Arc::new(RefCell::new(RefAny::new(heard.clone())));
    let mut window = make_window_with(&state, page);
    window.regenerate_layout().expect("initial layout");
    window.regenerate_layout().expect("settle");
    let _ = window.common.take_regeneration();
    (heard, window)
}

fn point(id: u64, (x, y): (f32, f32)) -> TouchPoint {
    TouchPoint {
        id,
        seat_id: PRIMARY_POINTER_SEAT,
        position: LogicalPosition { x, y },
        force: 0.5,
        major: 0.0,
        minor: 0.0,
        orientation_rad: 0.0,
        tool_type: TouchToolType::Unknown,
    }
}

/// The finger `id` lands, moves, lifts or is taken away, 20 ms after what was before.
fn finger(window: &mut HeadlessWindow, phase: TouchPhase, id: u64, at: (f32, f32)) {
    let _ = azul_core::task::advance_test_clock_ms(20);
    window.touch(phase, point(id, at), MouseAfter::IsGone);
}

/// From `from` to `to` in steps of 10 px or less, as a finger does.
fn slide(window: &mut HeadlessWindow, id: u64, from: (f32, f32), to: (f32, f32)) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let steps = ((dx * dx + dy * dy).sqrt() / 10.0).ceil().max(1.0);
    let mut done = 0.0;
    while done < steps {
        done += 1.0;
        let part = done / steps;
        finger(
            window,
            TouchPhase::Moved,
            id,
            (from.0 + dx * part, from.1 + dy * part),
        );
    }
}

/// Nothing is pressed, no finger is down, and no node is under the mouse.
fn nothing_is_left(window: &HeadlessWindow) {
    let state = window.common.current_window_state();
    assert!(!state.mouse_state.left_down, "the button is up");
    assert!(
        !matches!(
            state.mouse_state.cursor_position,
            CursorPosition::InWindow(_)
        ),
        "a finger leaves no pointer behind: {:?}",
        state.mouse_state.cursor_position
    );
    assert_eq!(state.touch_state.num_touches, 0);
    let lw = window.common.layout_window.as_ref().expect("layout window");
    assert_eq!(
        lw.hover_manager.current_hover_node_full(),
        None,
        "nothing stays hovered"
    );
    assert!(!lw.gesture_drag_manager.is_dragging(), "no drag is left");
}

/// The fault itself: a tap on a button is a click, one, and the button was pressed and released.
///
/// Mutation: a shell that changes the list of the fingers and tells no mouse (Wayland and X11 did): "button touched" and "button
/// let go" are all the page hears.
#[test]
fn a_tap_is_one_click() {
    let (heard, mut window) = settled_window();
    finger(&mut window, TouchPhase::Began, 0, BUTTON);
    assert_eq!(heard.count("button pressed"), 1, "{:?}", heard.all());
    assert_eq!(
        heard.count("button clicked"),
        0,
        "the click comes with the lift"
    );
    finger(&mut window, TouchPhase::Ended, 0, BUTTON);
    for once in [
        "button touched",
        "button pressed",
        "button released",
        "button clicked",
        "button let go",
    ] {
        assert_eq!(heard.count(once), 1, "{once}: {:?}", heard.all());
    }
    nothing_is_left(&window);
}

/// The click is where the finger landed, though it trembled over the edge of the button before it lifted.
#[test]
fn a_finger_that_trembles_clicks_where_it_landed() {
    let (heard, mut window) = settled_window();
    finger(&mut window, TouchPhase::Began, 0, (50.0, 38.0));
    finger(&mut window, TouchPhase::Moved, 0, (52.0, 41.0));
    finger(&mut window, TouchPhase::Ended, 0, (52.0, 42.0));
    assert_eq!(heard.count("button clicked"), 1, "{:?}", heard.all());
    assert_eq!(heard.count("other clicked"), 0);
    nothing_is_left(&window);
}

/// A finger that scrolls lifts without a click, on the row where it landed, on the one where it lifts, and also when it comes back
/// to where it was. The button it pressed is released.
#[test]
fn a_finger_that_scrolls_clicks_nothing() {
    for back in [false, true] {
        let (heard, mut window) = settled_window();
        finger(&mut window, TouchPhase::Began, 0, BUTTON);
        slide(&mut window, 0, BUTTON, OTHER);
        let end = if back {
            slide(&mut window, 0, OTHER, BUTTON);
            BUTTON
        } else {
            OTHER
        };
        finger(&mut window, TouchPhase::Ended, 0, end);
        assert_eq!(
            heard.count("button clicked"),
            0,
            "back: {back}: {:?}",
            heard.all()
        );
        assert_eq!(heard.count("other clicked"), 0, "back: {back}");
        assert_eq!(
            heard.count("button released"),
            1,
            "back: {back}: what was pressed is released"
        );
        nothing_is_left(&window);
    }
}

/// The compositor takes the finger away (a swipe with three fingers, the lock screen): no click, and nothing stays pressed.
#[test]
fn a_finger_that_the_system_takes_away_clicks_nothing() {
    let (heard, mut window) = settled_window();
    finger(&mut window, TouchPhase::Began, 0, BUTTON);
    finger(&mut window, TouchPhase::Cancelled, 0, BUTTON);
    assert_eq!(heard.count("button clicked"), 0, "{:?}", heard.all());
    assert_eq!(
        heard.count("button released"),
        1,
        "what was pressed is released"
    );
    nothing_is_left(&window);
    // Nor is it the first half of a double click.
    finger(&mut window, TouchPhase::Began, 0, BUTTON);
    finger(&mut window, TouchPhase::Ended, 0, BUTTON);
    assert_eq!(heard.count("button clicked"), 1);
    assert_eq!(heard.count("button double-clicked"), 0);
}

/// Two taps are two clicks and one double click.
#[test]
fn two_taps_are_a_double_click() {
    let (heard, mut window) = settled_window();
    for _ in 0..2 {
        finger(&mut window, TouchPhase::Began, 0, BUTTON);
        finger(&mut window, TouchPhase::Ended, 0, BUTTON);
    }
    assert_eq!(heard.count("button clicked"), 2, "{:?}", heard.all());
    assert_eq!(heard.count("button double-clicked"), 1);
}

/// The second finger of a hand presses nothing, wherever it lands, and the first still clicks.
#[test]
fn a_second_finger_clicks_nothing() {
    let (heard, mut window) = settled_window();
    finger(&mut window, TouchPhase::Began, 0, BUTTON);
    finger(&mut window, TouchPhase::Began, 1, OTHER);
    finger(&mut window, TouchPhase::Ended, 1, OTHER);
    assert_eq!(heard.count("other clicked"), 0, "{:?}", heard.all());
    finger(&mut window, TouchPhase::Ended, 0, BUTTON);
    assert_eq!(heard.count("button clicked"), 1);
    nothing_is_left(&window);
}

/// What a finger drags is dropped on the node under the finger, and the drop is no click.
#[test]
fn a_finger_drags_a_card_onto_a_day() {
    let (heard, mut window) = settled_window();
    finger(&mut window, TouchPhase::Began, 0, CARD);
    slide(&mut window, 0, CARD, DAY);
    assert_eq!(heard.count("card drag begins"), 1, "{:?}", heard.all());
    finger(&mut window, TouchPhase::Ended, 0, DAY);
    assert_eq!(heard.count("card drag ends"), 1, "{:?}", heard.all());
    assert_eq!(heard.count("dropped on the day"), 1);
    assert_eq!(heard.count("card clicked") + heard.count("day clicked"), 0);
    nothing_is_left(&window);
}

/// The pass after a change of the window's state, and the frame it owes.
fn tell_the_page(window: &mut HeadlessWindow) {
    let result = window.process_window_events(0);
    if result > azul_core::events::ProcessEventResult::DoNothing {
        window.service_frame(result);
    }
}

/// A finger as Windows tells it (`feed_pointer`): the list of the fingers and the gestures, in a message of its own. The mouse that
/// the system makes of it comes in others ([`mouse_of_windows`]).
fn pointer_of_windows(window: &mut HeadlessWindow, phase: TouchPhase, at: (f32, f32)) {
    let _ = azul_core::task::advance_test_clock_ms(10);
    window.snapshot_window_state_baseline("headless.test.wm_pointer");
    let finger = point(0, at);
    let down = match phase {
        TouchPhase::Began | TouchPhase::Moved => vec![finger],
        TouchPhase::Ended | TouchPhase::Cancelled => Vec::new(),
    };
    let touch_state = window.common.touch_state_mut();
    touch_state.num_touches = down.len();
    touch_state.touch_points = down.into();
    let now = azul_core::task::Instant::now();
    let window_position = window.common.current_window_state().position;
    let gestures = &mut window
        .common
        .layout_window
        .as_mut()
        .expect("layout window")
        .gesture_drag_manager;
    let at = finger.position;
    match phase {
        TouchPhase::Began => gestures.touch_down(0, at, now, window_position, at),
        TouchPhase::Moved => assert!(gestures.touch_move(0, at, now, at), "the finger is down"),
        TouchPhase::Ended => gestures.touch_up(0, at, now, at),
        TouchPhase::Cancelled => gestures.touch_cancel(0),
    }
    tell_the_page(window);
}

/// The mouse that Windows makes of the finger: `WM_MOUSEMOVE`, `WM_LBUTTONDOWN`, `WM_LBUTTONUP` (`record_mouse_sample`).
fn mouse_of_windows(window: &mut HeadlessWindow, at: (f32, f32), down: bool) {
    let _ = azul_core::task::advance_test_clock_ms(10);
    window.snapshot_window_state_baseline("headless.test.wm_mouse");
    let at = LogicalPosition { x: at.0, y: at.1 };
    let mouse = window.common.mouse_state_mut();
    let was_down = mouse.left_down;
    mouse.cursor_position = CursorPosition::InWindow(at);
    mouse.left_down = down;
    window.update_hit_test_at(at);
    let source = azul_core::events::PointerSource::Touchscreen;
    if !first_finger::is_recorded_as_a_finger(source, true) {
        record_headless_input(window, down && !was_down, was_down && !down);
    }
    tell_the_page(window);
}

/// A finger drags the card onto the day, up to the moment before it lifts.
fn drag_the_card_as_on_windows(window: &mut HeadlessWindow) {
    pointer_of_windows(window, TouchPhase::Began, CARD);
    mouse_of_windows(window, CARD, true);
    for step in 1..=10 {
        let at = (CARD.0, CARD.1 + (DAY.1 - CARD.1) * step as f32 / 10.0);
        pointer_of_windows(window, TouchPhase::Moved, at);
        let lw = window.common.layout_window.as_ref().expect("layout window");
        assert!(
            lw.gesture_drag_manager.detect_rotation().is_none(),
            "one finger turns nothing"
        );
        mouse_of_windows(window, at, true);
    }
}

/// One tap on a button of a Windows touch screen. The mouse of it can come while the finger is down, or all of it after the lift.
fn tap_as_on_windows(window: &mut HeadlessWindow, mouse_after_the_lift: bool) {
    pointer_of_windows(window, TouchPhase::Began, BUTTON);
    if mouse_after_the_lift {
        pointer_of_windows(window, TouchPhase::Ended, BUTTON);
        mouse_of_windows(window, BUTTON, true);
    } else {
        mouse_of_windows(window, BUTTON, true);
        pointer_of_windows(window, TouchPhase::Ended, BUTTON);
    }
    mouse_of_windows(window, BUTTON, false);
}

/// Windows tells a finger twice, as a finger and as a mouse. One tap is one click, and only the second tap makes a double click.
///
/// Mutation: the mouse of the finger recorded too (`is_recorded_as_a_finger` says no; so it was since July): the first tap is a
/// double click already, and opens the folder or maximises the window.
#[test]
fn one_tap_on_windows_is_no_double_click() {
    for mouse_after_the_lift in [false, true] {
        let (heard, mut window) = settled_window();
        tap_as_on_windows(&mut window, mouse_after_the_lift);
        assert_eq!(heard.count("button clicked"), 1, "{:?}", heard.all());
        assert_eq!(heard.count("button double-clicked"), 0);
        tap_as_on_windows(&mut window, mouse_after_the_lift);
        assert_eq!(heard.count("button clicked"), 2, "{:?}", heard.all());
        assert_eq!(heard.count("button double-clicked"), 1);
    }
}

/// Windows tells the lift of the finger first and the release of the button after it. The card is dropped once, with the button.
///
/// Mutation: the lift ends the drag while the button is held (since 14 December): nothing was dropped.
#[test]
fn a_finger_on_windows_drops_what_it_drags() {
    let (heard, mut window) = settled_window();
    drag_the_card_as_on_windows(&mut window);
    assert_eq!(heard.count("card drag begins"), 1, "{:?}", heard.all());
    pointer_of_windows(&mut window, TouchPhase::Ended, DAY);
    assert_eq!(heard.count("card drag ends"), 0, "the button is still held");
    mouse_of_windows(&mut window, DAY, false);
    assert_eq!(heard.count("card drag ends"), 1, "{:?}", heard.all());
    assert_eq!(heard.count("dropped on the day"), 1);
    // The mouse stays where the finger was, and tells nothing more.
    mouse_of_windows(&mut window, OTHER, false);
    assert_eq!(heard.count("card drag ends"), 1);
    assert_eq!(heard.count("dropped on the day"), 1);
}

/// Windows presses the button when the finger has moved already. The card is picked up once, from where the finger landed, and is
/// dropped once.
///
/// Mutation: a drag starts without a held button (`no_drag_starts_before_a_button_is_held`): what lies under the old place of the
/// mouse is picked up, and the card is not.
#[test]
fn a_finger_that_moves_before_windows_presses_the_button_drags_what_it_landed_on() {
    let (heard, mut window) = settled_window();
    mouse_of_windows(&mut window, OTHER, false);
    pointer_of_windows(&mut window, TouchPhase::Began, CARD);
    for step in [10.0, 20.0] {
        pointer_of_windows(&mut window, TouchPhase::Moved, (CARD.0, CARD.1 + step));
    }
    assert_eq!(heard.count("card drag begins"), 0, "nothing is pressed yet");
    mouse_of_windows(&mut window, CARD, true);
    pointer_of_windows(&mut window, TouchPhase::Moved, DAY);
    mouse_of_windows(&mut window, DAY, true);
    pointer_of_windows(&mut window, TouchPhase::Ended, DAY);
    mouse_of_windows(&mut window, DAY, false);
    assert_eq!(heard.count("card drag begins"), 1, "{:?}", heard.all());
    assert_eq!(heard.count("card drag ends"), 1, "{:?}", heard.all());
    assert_eq!(heard.count("dropped on the day"), 1);
}

/// Windows gives a finger to somebody else (a pan of its own) and tells no lift. The page hears the end, no finger is left, and
/// one that lands next is alone: it turns and zooms nothing.
///
/// Mutation: no `the_finger_is_lost`: the finger stays in the list, and a mouse selects no text in this window any more.
#[test]
fn a_finger_that_the_system_takes_leaves_the_list() {
    use azul_core::events::ProcessEventResult;
    let (_, mut window) = settled_window();
    pointer_of_windows(&mut window, TouchPhase::Began, CARD);
    let result = first_finger::the_finger_is_lost(&mut window, 0);
    window.service_frame(result);
    let fingers = |window: &HeadlessWindow| {
        window
            .common
            .current_window_state()
            .touch_state
            .touch_points
            .as_ref()
            .len()
    };
    assert_eq!(fingers(&window), 0);
    let again = first_finger::the_finger_is_lost(&mut window, 0);
    assert_eq!(again, ProcessEventResult::DoNothing, "it is gone already");
    pointer_of_windows(&mut window, TouchPhase::Began, DAY);
    let lw = window.common.layout_window.as_ref().expect("layout window");
    assert!(lw.gesture_drag_manager.detect_rotation().is_none());
    assert_eq!(fingers(&window), 1);
}

/// A finger lands while the window still has one whose end nobody told. The first finger ends every other one, a further finger
/// only the one with its own number.
#[test]
fn a_finger_that_lands_ends_the_ones_that_cannot_be_down() {
    use first_finger::Landing;
    for (landing, id, left) in [
        (Landing::First, 9, Vec::new()),
        (Landing::Another, 1, vec![0]),
        (Landing::Another, 9, vec![0, 1]),
    ] {
        let (_, mut window) = settled_window();
        let touch_state = window.common.touch_state_mut();
        touch_state.touch_points = vec![point(0, CARD), point(1, DAY)].into();
        touch_state.num_touches = 2;
        let result = first_finger::lost_fingers_end(&mut window, id, landing);
        window.service_frame(result);
        let state = &window.common.current_window_state().touch_state;
        let ids: Vec<u64> = state.touch_points.as_ref().iter().map(|p| p.id).collect();
        assert_eq!(ids, left, "{landing:?} {id}");
        assert_eq!(state.num_touches, left.len());
    }
}

/// The window loses the focus while a button is held. What the pointer did is over, and the finger that lands next is alone.
///
/// Mutation: only the buttons are cleared: the session of the mouse stays open, and one finger zooms.
#[test]
fn a_held_button_and_its_gesture_end_with_the_focus() {
    let (_, mut window) = settled_window();
    window.snapshot_window_state_baseline("headless.test.press");
    window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(LogicalPosition {
        x: CARD.0,
        y: CARD.1,
    });
    window.common.mouse_state_mut().left_down = true;
    record_headless_input(&mut window, true, false);
    tell_the_page(&mut window);
    let session_is_open = |window: &HeadlessWindow| {
        let lw = window.common.layout_window.as_ref().expect("layout window");
        lw.gesture_drag_manager
            .get_current_session()
            .is_some_and(|session| !session.ended)
    };
    assert!(session_is_open(&window));

    window.snapshot_window_state_baseline("headless.test.focus_lost");
    first_finger::buttons_go_with_the_focus(&mut window.common);
    tell_the_page(&mut window);
    assert!(!session_is_open(&window));
    nothing_is_held(&window);
}

fn nothing_is_held(window: &HeadlessWindow) {
    assert!(!window
        .common
        .current_window_state()
        .mouse_state
        .mouse_down());
}

/// A move of the mouse that names fewer held buttons than the window knows tells of a lost release. One that names more does not:
/// the button went down in another window.
#[test]
fn a_move_tells_that_a_button_was_lost() {
    use azul_core::events::MouseButtonState;
    let held = |left_down, right_down, middle_down| MouseButtonState {
        left_down,
        right_down,
        middle_down,
    };
    let none = held(false, false, false);
    let left = held(true, false, false);
    assert!(first_finger::a_button_was_lost(left, none));
    assert!(first_finger::a_button_was_lost(
        left,
        held(false, true, true)
    ));
    assert!(first_finger::a_button_was_lost(
        held(false, true, false),
        none
    ));
    assert!(first_finger::a_button_was_lost(
        held(false, false, true),
        none
    ));
    assert!(!first_finger::a_button_was_lost(left, left));
    assert!(!first_finger::a_button_was_lost(none, left));
}

/// The button never comes up: a dialog, another window that takes the mouse, or a touch that the system calls off. The drag ends
/// all the same, once, whether the finger or the button is lost first, and also when the release comes after all. Nothing is
/// dropped or clicked, and the next tap is a click.
///
/// Mutation: no `the_button_is_lost`: the card hangs on the pointer until something else lets go.
#[test]
fn a_button_that_never_comes_up_ends_the_drag_once() {
    use azul_core::events::ProcessEventResult;
    for (finger_goes_first, how) in [
        (true, TouchPhase::Ended),
        (true, TouchPhase::Cancelled),
        (false, TouchPhase::Ended),
    ] {
        let (heard, mut window) = settled_window();
        drag_the_card_as_on_windows(&mut window);
        if finger_goes_first {
            pointer_of_windows(&mut window, how, DAY);
        }
        let result = first_finger::the_button_is_lost(&mut window, "headless.test.lost");
        window.service_frame(result);
        assert_eq!(heard.count("card drag ends"), 1, "{:?}", heard.all());
        let again = first_finger::the_button_is_lost(&mut window, "headless.test.lost");
        assert_eq!(again, ProcessEventResult::DoNothing, "nothing is held");
        if !finger_goes_first {
            pointer_of_windows(&mut window, how, DAY);
        }
        nothing_is_left(&window);

        mouse_of_windows(&mut window, DAY, false);
        assert_eq!(heard.count("card drag ends"), 1, "{:?}", heard.all());
        assert_eq!(heard.count("dropped on the day"), 0);
        assert_eq!(heard.count("card clicked") + heard.count("day clicked"), 0);

        tap_as_on_windows(&mut window, false);
        assert_eq!(heard.count("button clicked"), 1, "{:?}", heard.all());
        assert_eq!(heard.count("button double-clicked"), 0);
    }
}

/// A drag that the system takes away drops nothing, and the card hears that it is over.
#[test]
fn a_drag_that_the_system_takes_away_drops_nothing() {
    let (heard, mut window) = settled_window();
    finger(&mut window, TouchPhase::Began, 0, CARD);
    slide(&mut window, 0, CARD, DAY);
    finger(&mut window, TouchPhase::Cancelled, 0, DAY);
    assert_eq!(heard.count("card drag ends"), 1, "{:?}", heard.all());
    assert_eq!(heard.count("dropped on the day"), 0);
    nothing_is_left(&window);
}

/// The system never told the lift of a finger, and the next one has the same name (Wayland counts from 0 again): the old one is
/// taken away, the new one taps.
#[test]
fn a_lost_lift_does_not_cost_the_next_tap() {
    let (heard, mut window) = settled_window();
    finger(&mut window, TouchPhase::Began, 0, OTHER);
    finger(&mut window, TouchPhase::Began, 0, BUTTON);
    finger(&mut window, TouchPhase::Ended, 0, BUTTON);
    assert_eq!(heard.count("other clicked"), 0, "{:?}", heard.all());
    assert_eq!(heard.count("button clicked"), 1);
    // The end of a finger that is not down is nothing.
    finger(&mut window, TouchPhase::Ended, 0, BUTTON);
    finger(&mut window, TouchPhase::Moved, 7, BUTTON);
    assert_eq!(heard.count("button clicked"), 1);
    nothing_is_left(&window);
}

/// A machine with a mouse of its own: the mouse rests on a row while a finger taps another one. Afterwards the mouse is where it
/// was, so that its wheel and its buttons work without a move first; and the lift of a finger that scrolled is no click where the
/// mouse rests.
///
/// Mutation: the mouse goes back in the pass that releases the button: the row under it is clicked.
#[test]
fn the_mouse_of_the_machine_is_where_it_was_after_a_finger() {
    let (heard, mut window) = settled_window();
    let mouse = LogicalPosition {
        x: OTHER.0,
        y: OTHER.1,
    };
    let put_mouse = |window: &mut HeadlessWindow| {
        window.snapshot_window_state_baseline("headless.test.mouse");
        window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(mouse);
        window.update_hit_test_at(mouse);
        let _ = window.process_window_events(0);
    };
    put_mouse(&mut window);
    for (from, to) in [(BUTTON, BUTTON), (OTHER, DAY)] {
        window.touch(TouchPhase::Began, point(0, from), MouseAfter::GoesBack);
        for step in [0.25, 0.5, 0.75, 1.0] {
            let at = (
                from.0 + (to.0 - from.0) * step,
                from.1 + (to.1 - from.1) * step,
            );
            window.touch(TouchPhase::Moved, point(0, at), MouseAfter::GoesBack);
        }
        window.touch(TouchPhase::Ended, point(0, to), MouseAfter::GoesBack);
        let state = window.common.current_window_state();
        assert_eq!(
            state.mouse_state.cursor_position,
            CursorPosition::InWindow(mouse)
        );
        assert!(!state.mouse_state.left_down);
    }
    assert_eq!(
        heard.count("button clicked"),
        1,
        "the tap: {:?}",
        heard.all()
    );
    assert_eq!(
        heard.count("other clicked"),
        0,
        "the finger that scrolled, with the mouse on the row where it landed"
    );
}

/// A finger that lies flatter and stays where it is (`wl_touch.shape`) is still a tap, and the change is told: the next event finds
/// no difference that nobody spoke of (in a debug build `snapshot_window_state_baseline` stops on one).
///
/// Mutation: the shape written into the list of the fingers without `first_finger::contact`.
#[test]
fn a_finger_that_only_changes_its_shape_is_still_a_tap() {
    let (heard, mut window) = settled_window();
    finger(&mut window, TouchPhase::Began, 0, BUTTON);
    let flat = TouchPoint {
        major: 14.0,
        minor: 9.0,
        orientation_rad: 0.5,
        tool_type: TouchToolType::Finger,
        ..point(0, BUTTON)
    };
    window.touch(TouchPhase::Moved, flat, MouseAfter::IsGone);
    let state = window.common.current_window_state();
    assert_eq!(state.touch_state.touch_points.as_ref(), [flat]);
    assert!(state.mouse_state.left_down, "it is still down");
    window.snapshot_window_state_baseline("headless.test.after_the_shape");
    finger(&mut window, TouchPhase::Ended, 0, BUTTON);
    assert_eq!(heard.count("button clicked"), 1, "{:?}", heard.all());
    nothing_is_left(&window);
}

/// The list of the fingers that a test injects goes the same way: a finger that is new lands, one that is gone lifts.
#[test]
fn an_injected_finger_taps() {
    let (heard, mut window) = settled_window();
    window.inject_touch_points([point(3, BUTTON)]);
    window.inject_touch_points([]);
    assert_eq!(heard.count("button clicked"), 1, "{:?}", heard.all());
    nothing_is_left(&window);
}
