//! The one tooltip of a window: when it opens, that it holds still, when it goes, and where it stands.

use alloc::{string::String, vec, vec::Vec};

use azul_core::{
    dom::{AttributeType, Dom, DomNodeId},
    events::{EventData, EventSource},
    geom::LogicalSize,
    hit_test::{FullHitTest, HitTest, HitTestItem},
    resources::RendererResources,
    styled_dom::StyledDom,
    window::CursorPosition,
};
use azul_css::system::DarkLightMode;
use rust_fontconfig::FcFontCache;

use super::*;
use crate::{callbacks::ExternalSystemCallbacks, managers::hover::InputPointId};

const DELAY: u64 = 500;

fn after(start: &Instant, ms: u64) -> Instant {
    start.add_optional_duration(Some(&Duration::System(SystemTimeDiff::from_millis(ms))))
}

fn at(x: f32, y: f32) -> LogicalPosition {
    LogicalPosition::new(x, y)
}

fn says(node: usize, text: &str, via: Via) -> Subject {
    Subject { owner: Some(root_node(node)), text: AzString::from(text), anchor: None, via }
}

fn event(event_type: EventType, now: &Instant) -> SyntheticEvent {
    SyntheticEvent::new(event_type, EventSource::User, root_node(0), now.clone(), EventData::None)
}

/// A manager, a clock and a screen that keeps every order it gets.
struct Bench {
    tips: TooltipManager,
    start: Instant,
    ms: u64,
    seen: Seen,
    /// `show <text>`, `hide`, with the time.
    log: Vec<(u64, String)>,
    /// When the timer fires next, and how long after that again.
    due: Option<u64>,
    every: u64,
    fired: u32,
    opacity: f32,
}

impl Bench {
    fn new() -> Self {
        Self {
            tips: TooltipManager::default(),
            start: Instant::now(),
            ms: 0,
            seen: Seen {
                path: Vec::new(),
                hovered: None,
                focus: None,
                focused: None,
                pointer: None,
                pressed: false,
                delay_ms: DELAY,
                fades: false,
            },
            log: Vec::new(),
            due: None,
            every: 0,
            fired: 0,
            opacity: 0.0,
        }
    }

    fn pass(&mut self) {
        let now = after(&self.start, self.ms);
        let pointer = self.seen.pointer.unwrap_or(LogicalPosition::zero());
        let orders = self.tips.step(&now, &self.seen, &|_| {
            Some(FloatingPlacement::tooltip_at_pointer(pointer, cursor_image(None), None))
        });
        if orders.hide {
            self.log.push((self.ms, "hide".into()));
        }
        if let Some((text, _, opacity)) = orders.show {
            self.log.push((self.ms, alloc::format!("show {}", text.as_str())));
            self.opacity = opacity;
        }
        if let Some(opacity) = orders.opacity {
            self.opacity = opacity;
        }
        if let Some(ms) = orders.wake_ms {
            self.due = Some(self.ms + ms);
            self.every = ms;
        } else if orders.sleep {
            self.due = None;
        }
    }

    /// The pointer comes to `position`, on `node` (which says `text`) or on nothing.
    fn pointer(&mut self, position: LogicalPosition, node: Option<(usize, &str)>) {
        self.seen.pointer = Some(position);
        self.seen.path = node.iter().map(|(node, _)| root_node(*node)).collect();
        self.seen.hovered = node
            .filter(|(_, text)| !text.is_empty())
            .map(|(node, text)| says(node, text, Via::Pointer));
        self.pass();
    }

    fn input(&mut self, event_type: EventType) {
        let now = after(&self.start, self.ms);
        self.tips.note_events(&[event(event_type, &now)]);
    }

    /// Time passes; the timer fires when it is due.
    fn wait(&mut self, ms: u64) {
        let end = self.ms + ms;
        while let Some(due) = self.due.filter(|due| *due <= end) {
            self.ms = due.max(self.ms);
            self.due = Some(self.ms + self.every);
            self.fired += 1;
            assert!(self.fired < 10_000, "the timer never comes to rest");
            self.tips.note_timer();
            self.pass();
        }
        self.ms = end;
    }

    fn log(&self) -> Vec<(u64, &str)> {
        self.log.iter().map(|(ms, what)| (*ms, what.as_str())).collect()
    }
}

const SAVE: Option<(usize, &str)> = Some((3, "Save"));
const OPEN: Option<(usize, &str)> = Some((7, "Open"));

#[test]
fn a_tip_opens_once_the_pointer_has_rested_for_the_delay_and_stays() {
    let mut bench = Bench::new();
    bench.pointer(at(10.0, 10.0), SAVE);
    bench.wait(DELAY - 1);
    assert!(bench.log().is_empty(), "before the delay is over");
    bench.wait(60_000);
    assert_eq!(bench.log(), [(DELAY, "show Save")], "a minute later it is still there");
    assert_eq!(bench.due, None, "an open tip that nobody leaves needs no timer");
    assert!(bench.fired <= 2, "{} wakes for one tip", bench.fired);
}

#[test]
fn moving_inside_the_element_neither_hides_nor_moves_nor_shows_it_again() {
    let mut bench = Bench::new();
    bench.pointer(at(10.0, 10.0), SAVE);
    bench.wait(DELAY);
    let stands = bench.tips.visible_placement().copied();
    assert!(stands.is_some());
    for step in 0..200_u16 {
        bench.pointer(at(10.0 + f32::from(step), 12.0), SAVE);
        bench.wait(7);
    }
    assert_eq!(bench.log(), [(DELAY, "show Save")]);
    assert_eq!(bench.tips.visible_placement().copied(), stands, "it stands where it opened");
}

#[test]
fn a_pointer_on_its_way_over_an_element_opens_nothing_and_starts_no_timer_per_move() {
    let mut bench = Bench::new();
    let mut started = 0;
    for step in 0..100_u16 {
        let before = bench.due;
        bench.pointer(at(10.0 * f32::from(step), 10.0), SAVE);
        started += u32::from(bench.due != before);
        bench.wait(16);
    }
    assert!(bench.log().is_empty(), "it never rested");
    assert!(started <= 5, "{started} timers started for 100 moves in 1.6 s");
    // A hand that holds still trembles.
    for step in 0..40_u16 {
        bench.pointer(at(990.0 + f32::from(step % 3), 10.0), SAVE);
        bench.wait(16);
    }
    assert_eq!(bench.log().len(), 1, "{:?}", bench.log());
}

#[test]
fn it_goes_a_moment_after_the_pointer_left_so_a_gap_does_not_blink() {
    let mut bench = Bench::new();
    bench.pointer(at(10.0, 10.0), SAVE);
    bench.wait(DELAY);
    bench.pointer(at(50.0, 10.0), None);
    bench.wait(60);
    bench.pointer(at(60.0, 10.0), SAVE);
    bench.wait(1000);
    assert_eq!(bench.log(), [(DELAY, "show Save")], "back within {LEAVE_MS} ms: it never went");

    bench.pointer(at(50.0, 10.0), None);
    bench.wait(1000);
    assert_eq!(bench.log().len(), 2);
    assert_eq!(bench.log()[1], (DELAY + 60 + 1000 + LEAVE_MS, "hide"));
    assert_eq!(bench.due, None, "nothing left to wait for");
}

#[test]
fn the_next_elements_tip_opens_at_once_while_one_was_just_visible() {
    let mut bench = Bench::new();
    bench.pointer(at(10.0, 10.0), SAVE);
    bench.wait(DELAY);
    bench.pointer(at(50.0, 10.0), OPEN);
    assert_eq!(bench.log(), [(500, "show Save"), (500, "show Open")], "in its place, without a hide");

    // Over a gap.
    bench.pointer(at(80.0, 10.0), None);
    bench.wait(900);
    assert_eq!(bench.log()[2], (600, "hide"));
    bench.pointer(at(90.0, 10.0), SAVE);
    assert_eq!(bench.log()[3], (1400, "show Save"), "one was visible less than a second ago");

    // Much later, the delay counts again.
    bench.pointer(at(80.0, 10.0), None);
    bench.wait(3000);
    bench.pointer(at(90.0, 10.0), OPEN);
    assert_eq!(bench.log().len(), 5);
    bench.wait(DELAY);
    assert_eq!(bench.log()[5], (4400 + DELAY, "show Open"));
}

#[test]
fn an_input_takes_it_away_at_once_and_it_stays_away_until_the_pointer_left() {
    for input in [
        EventType::KeyDown,
        EventType::MouseDown,
        EventType::DragStart,
        EventType::TouchStart,
        EventType::WindowFocusOut,
    ] {
        let mut bench = Bench::new();
        bench.pointer(at(10.0, 10.0), SAVE);
        bench.wait(DELAY + 200);
        bench.input(input);
        bench.pass();
        assert_eq!(bench.log()[1..], [(DELAY + 200, "hide")], "{input:?}");
        bench.pointer(at(14.0, 10.0), SAVE);
        bench.wait(5000);
        assert_eq!(bench.log().len(), 2, "{input:?}: the pointer never left the element");

        // The neighbour has its delay again, not the tip of a click.
        bench.pointer(at(50.0, 10.0), OPEN);
        assert_eq!(bench.log().len(), 2, "{input:?}");
        bench.wait(DELAY);
        assert_eq!(bench.log().last(), Some(&(DELAY + 200 + 5000 + DELAY, "show Open")));
        bench.pointer(at(10.0, 10.0), SAVE);
        assert_eq!(bench.log().last().map(|(_, what)| *what), Some("show Save"), "{input:?}: come back");
    }
}

#[test]
fn an_input_during_the_delay_calls_it_off() {
    let mut bench = Bench::new();
    bench.pointer(at(10.0, 10.0), SAVE);
    bench.wait(DELAY - 100);
    bench.input(EventType::KeyDown);
    bench.pass();
    bench.wait(5000);
    assert!(bench.log().is_empty(), "{:?}", bench.log());
}

#[test]
fn after_the_wheel_the_pointer_has_to_rest_again() {
    let mut bench = Bench::new();
    bench.pointer(at(10.0, 10.0), SAVE);
    bench.wait(DELAY);
    for _ in 0..10 {
        bench.input(EventType::Scroll);
        bench.pass();
        bench.wait(20);
    }
    assert_eq!(bench.log()[1..], [(DELAY, "hide")]);
    bench.wait(DELAY);
    assert_eq!(bench.log().len(), 3, "it rests on the same element: {:?}", bench.log());
    assert_eq!(bench.log()[2], (DELAY + 180 + DELAY, "show Save"));
}

#[test]
fn nothing_opens_while_a_button_is_held() {
    let mut bench = Bench::new();
    bench.input(EventType::MouseDown);
    bench.seen.pressed = true;
    bench.pointer(at(10.0, 10.0), SAVE);
    bench.wait(2000);
    bench.pointer(at(50.0, 10.0), OPEN);
    bench.wait(2000);
    assert!(bench.log().is_empty(), "a drag over titled elements: {:?}", bench.log());
}

#[test]
fn the_keyboard_opens_it_for_the_control_it_is_on() {
    let mut bench = Bench::new();
    let mut focus = |bench: &mut Bench, node: usize, text: &str| {
        bench.input(EventType::KeyDown);
        bench.seen.focus = Some(root_node(node));
        bench.seen.focused = Some(says(node, text, Via::Focus));
        bench.pass();
    };
    focus(&mut bench, 3, "Save");
    bench.wait(DELAY);
    assert_eq!(bench.log(), [(DELAY, "show Save")]);
    // Tab goes on: the next one at once.
    focus(&mut bench, 7, "Open");
    assert_eq!(bench.log().last(), Some(&(DELAY, "show Open")));
    // Escape: gone, and the focus that stays brings it back as little as time does.
    bench.wait(300);
    bench.input(EventType::KeyDown);
    bench.pass();
    assert_eq!(bench.log().last(), Some(&(DELAY + 300, "hide")));
    bench.wait(5000);
    assert_eq!(bench.log().last(), Some(&(DELAY + 300, "hide")));
}

#[test]
fn the_pointer_takes_over_from_the_keyboard_when_it_moves() {
    let mut bench = Bench::new();
    bench.pointer(at(10.0, 10.0), OPEN);
    bench.input(EventType::KeyDown);
    bench.seen.focus = Some(root_node(3));
    bench.seen.focused = Some(says(3, "Save", Via::Focus));
    bench.pass();
    bench.wait(DELAY);
    assert_eq!(bench.log(), [(DELAY, "show Save")], "the pointer lies still on another control");
    bench.pointer(at(90.0, 10.0), None);
    bench.wait(1000);
    assert_eq!(bench.log().len(), 1, "over nothing, the keyboard's tip stays: {:?}", bench.log());
    bench.pointer(at(50.0, 10.0), OPEN);
    assert_eq!(bench.log().last(), Some(&(DELAY + 1000, "show Open")));
    bench.pointer(at(90.0, 10.0), None);
    bench.wait(1000);
    assert_eq!(bench.log().last().map(|(_, what)| *what), Some("hide"), "it does not come back");
}

#[test]
fn a_tip_fades_in_and_out_in_a_few_steps_where_animations_are_on() {
    let mut bench = Bench::new();
    bench.seen.fades = true;
    bench.pointer(at(10.0, 10.0), SAVE);
    bench.wait(DELAY + FADE_MS / 2);
    assert!(bench.opacity > 0.2 && bench.opacity < 0.8, "half way: {}", bench.opacity);
    bench.wait(FADE_MS);
    assert!((bench.opacity - 1.0).abs() < f32::EPSILON);
    assert_eq!(bench.due, None, "the fade is over");
    // The next one takes its place, at full strength.
    bench.pointer(at(50.0, 10.0), OPEN);
    assert!((bench.opacity - 1.0).abs() < f32::EPSILON);
    bench.pointer(at(90.0, 10.0), None);
    bench.wait(LEAVE_MS + FADE_MS / 2);
    assert!(bench.opacity < 0.8 && bench.log().len() == 2, "on its way out");
    bench.wait(FADE_MS);
    assert_eq!(bench.log().last().map(|(_, what)| *what), Some("hide"));
    assert_eq!(bench.due, None);
    assert!(bench.fired < 40, "{} wakes for two fades", bench.fired);
}

#[test]
fn a_widgets_tip_follows_the_rules_of_a_title() {
    let mut bench = Bench::new();
    let button = root_node(3);
    let label = root_node(4);
    let ask = |bench: &mut Bench| {
        bench.tips.ask(TooltipCause::Hover(button), &AzString::from("Saves the file"), None);
    };
    let on = |bench: &mut Bench, path: Vec<DomNodeId>| {
        bench.seen.pointer = Some(at(10.0, 10.0));
        bench.seen.hovered = path.iter().find_map(|node| bench.tips.hover_offer(*node));
        bench.seen.path = path;
        bench.pass();
    };
    ask(&mut bench);
    on(&mut bench, vec![button]);
    bench.wait(DELAY);
    assert_eq!(bench.log(), [(DELAY, "show Saves the file")]);
    on(&mut bench, vec![label, button]);
    bench.wait(2000);
    assert_eq!(bench.log().len(), 1, "onto the label of the button: {:?}", bench.log());
    // It takes its tip back as it hears the pointer leave.
    bench.tips.withdraw(TooltipCause::Hover(button));
    on(&mut bench, vec![]);
    bench.wait(1000);
    assert_eq!(bench.log().last(), Some(&(DELAY + 2000 + LEAVE_MS, "hide")));
}

#[test]
fn a_call_opens_at_once_and_goes_with_the_pointer_or_a_call() {
    let mut bench = Bench::new();
    let button = root_node(3);
    bench.pointer(at(10.0, 10.0), Some((3, "")));
    bench.input(EventType::MouseDown);
    bench.tips.ask(TooltipCause::Call(Some(button)), &AzString::from("Copied"), None);
    bench.pass();
    assert_eq!(bench.log(), [(0, "show Copied")]);
    bench.pointer(at(90.0, 10.0), None);
    bench.wait(1000);
    assert_eq!(bench.log().last(), Some(&(LEAVE_MS, "hide")));

    // From a timer: nothing to leave, so it stays until it is taken back.
    bench.tips.ask(TooltipCause::Call(None), &AzString::from("Ready"), None);
    bench.pass();
    bench.wait(20_000);
    assert_eq!(bench.log().last(), Some(&(1000, "show Ready")));
    bench.tips.withdraw(TooltipCause::Call(None));
    bench.pass();
    assert_eq!(bench.log().last(), Some(&(21_000, "hide")));
}

/// An app with a delay of its own: MouseEnter starts a timer that shows the tip, MouseLeave hides it.
#[test]
fn an_element_takes_back_the_tip_its_timer_showed() {
    let mut bench = Bench::new();
    bench.pointer(at(10.0, 10.0), Some((3, "")));
    bench.tips.ask(TooltipCause::Call(None), &AzString::from("Ready"), None);
    bench.pass();
    bench.wait(2000);
    assert_eq!(bench.log(), [(0, "show Ready")]);
    bench.tips.withdraw(TooltipCause::Hover(root_node(3)));
    bench.pointer(at(90.0, 10.0), None);
    bench.wait(1000);
    assert_eq!(bench.log().last(), Some(&(2000 + LEAVE_MS, "hide")));
}

#[test]
fn the_cause_of_a_request_is_the_event_its_callback_heard() {
    let node = root_node(5);
    for event in [EventType::MouseEnter, EventType::MouseOver, EventType::MouseMove, EventType::MouseLeave] {
        assert_eq!(TooltipCause::of_event(event, node), TooltipCause::Hover(node));
    }
    for event in [EventType::Focus, EventType::FocusIn, EventType::Blur, EventType::FocusOut] {
        assert_eq!(TooltipCause::of_event(event, node), TooltipCause::Focus(node));
    }
    for event in [EventType::Click, EventType::LongPress, EventType::KeyDown] {
        assert_eq!(TooltipCause::of_event(event, node), TooltipCause::Call(Some(node)));
    }
}

#[test]
fn a_rebuilt_page_keeps_the_tip_of_an_element_that_stays_and_drops_that_of_one_that_goes() {
    let mut bench = Bench::new();
    bench.pointer(at(10.0, 10.0), SAVE);
    bench.wait(DELAY);
    // Another node in front of it: 3 is 4 now.
    bench.tips.remap_node_ids(DomId::ROOT_ID, &NodeIdMap::from_pairs([(NodeId::new(3), NodeId::new(4))]));
    bench.pointer(at(10.0, 10.0), Some((4, "Save")));
    bench.wait(1000);
    assert_eq!(bench.log().len(), 1, "{:?}", bench.log());
    // Its title is another one now: it changes in place.
    bench.pointer(at(10.0, 10.0), Some((4, "Saved")));
    assert_eq!(bench.log().last(), Some(&(DELAY + 1000, "show Saved")));

    bench.tips.remap_node_ids(DomId::ROOT_ID, &NodeIdMap::default());
    assert!(!bench.tips.is_idle(), "the shell still shows it");
    bench.pointer(at(10.0, 10.0), None);
    assert_eq!(bench.log().last(), Some(&(DELAY + 1000, "hide")), "at once: there is nothing to explain");
}

#[test]
fn a_tip_is_never_longer_than_anybody_reads() {
    let long = AzString::from("\u{e4}".repeat(5000));
    let cut = shortened(&long);
    assert_eq!(cut.as_str().chars().count(), MAX_CHARS + 1);
    assert!(cut.as_str().ends_with('\u{2026}'));
    assert_eq!(shortened(&AzString::from("  Save\n")).as_str(), "Save");
}

// ---- in a window ----

/// `body > [div aria-label="Named" alt="Picture"(2), div title="Advice" aria-label="Named"(3) >
/// [p(4) > "Label"(5), div title=""(6)], div(7) 600 px high with a title]`, 40 px a row.
fn window() -> (LayoutWindow, FullWindowState) {
    let row = || Dom::create_div().with_css("height: 40px;");
    let mut dom = Dom::create_html().with_child(
        Dom::create_body()
            .with_css("margin: 0;")
            .with_child(
                row()
                    .with_attribute(AttributeType::AriaLabel(AzString::from("Named")))
                    .with_attribute(AttributeType::Alt(AzString::from("Picture"))),
            )
            .with_child(
                row()
                    .with_attribute(AttributeType::AriaLabel(AzString::from("Named")))
                    .with_attribute(AttributeType::Title(AzString::from("Advice")))
                    .with_child(Dom::create_p().with_css("margin: 0;").with_child(
                        Dom::create_text_do_not_use_without_block_level_wrapper("Label"),
                    ))
                    .with_child(
                        Dom::create_div()
                            .with_css("height: 10px;")
                            .with_attribute(AttributeType::Title(AzString::from(""))),
                    ),
            )
            .with_child(
                Dom::create_div()
                    .with_css("height: 600px;")
                    .with_attribute(AttributeType::Title(AzString::from("Drop pictures here"))),
            ),
    );
    let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(800.0, 700.0);
    lw.current_window_state = state.clone();
    lw.layout_and_generate_display_list(
        styled,
        &state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the layout");
    (lw, state)
}

/// The pointer comes to `position`, on `node`.
fn hover(lw: &mut LayoutWindow, state: &mut FullWindowState, node: usize, position: LogicalPosition) {
    state.mouse_state.cursor_position = CursorPosition::InWindow(position);
    let mut hit = FullHitTest::empty(None);
    hit.hovered_nodes
        .entry(DomId::ROOT_ID)
        .or_insert_with(HitTest::empty)
        .regular_hit_test_nodes
        .insert(
            NodeId::new(node),
            HitTestItem {
                point_in_viewport: position,
                point_relative_to_item: Default::default(),
                is_focusable: false,
                is_virtual_view_hit: None,
                hit_depth: 0,
            },
        );
    lw.hover_manager.push_hit_test(InputPointId::Mouse, hit);
}

/// What is shown once the pointer has rested on `node`.
fn shown_for(node: usize, position: LogicalPosition) -> Option<TooltipView> {
    let (mut lw, mut state) = window();
    let style = SystemStyle::default();
    let start = Instant::now();
    hover(&mut lw, &mut state, node, position);
    let first = lw.tooltip_step(&start, &state, &style);
    assert!(!first.iter().any(|c| matches!(c, TooltipCommand::Show(_))), "not before the delay");
    let later = after(&start, u64::from(style.input.hover_time_ms));
    lw.tooltip.note_timer();
    lw.tooltip_step(&later, &state, &style).into_iter().find_map(|command| match command {
        TooltipCommand::Show(tip) => Some(tip),
        _ => None,
    })
}

#[test]
fn the_delay_of_a_system_that_names_none_is_half_a_second() {
    assert_eq!(SystemStyle::default().input.hover_time_ms, 500);
}

/// As in Chrome, an accessible name (aria-label) or an image's alt text shows no tooltip.
#[test]
fn only_a_title_is_a_tooltip_never_an_aria_label_or_an_alt() {
    assert!(shown_for(2, at(100.0, 20.0)).is_none());
    let tip = shown_for(3, at(100.0, 50.0)).expect("the title");
    assert_eq!(tip.text.as_str(), "Advice");
}

/// As in a browser, a title holds for everything inside its element, and an empty one silences it.
#[test]
fn a_title_holds_inside_its_element() {
    assert_eq!(shown_for(5, at(100.0, 50.0)).expect("on the label").text.as_str(), "Advice");
    assert!(shown_for(6, at(100.0, 75.0)).is_none(), "title=\"\" says nothing");
}

/// The title of a `<transient-window>` is what its own window is called, not a tip for all it holds.
#[test]
fn the_name_of_a_panel_that_can_be_torn_off_is_no_tooltip() {
    let panel = Dom::create_node(azul_core::dom::NodeType::TransientWindow(
        azul_core::transient::TransientWindowConfig::opened()
            .with_dock(azul_core::transient::TransientDock::Inline),
    ))
    .with_attribute(AttributeType::Title(AzString::from("Tools")))
    .with_child(Dom::create_div().with_css("height: 40px;"));
    let mut dom = Dom::create_html().with_child(Dom::create_body().with_child(panel));
    let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let state = FullWindowState::default();
    lw.layout_and_generate_display_list(
        styled,
        &state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the layout");
    assert_eq!(lw.title_subject(root_node(2), Via::Pointer), None);
}

/// Under a row 40 px high; at the pointer in a box 600 px high.
#[test]
fn it_stands_near_the_pointer_and_under_a_small_control() {
    let size = LogicalSize::new(120.0, 22.0);
    let row = shown_for(3, at(100.0, 45.0)).expect("the title").placement.preferred_origin(size);
    assert_eq!((row.x, row.y), (100.0, 80.0 + 4.0), "under the row, at the pointer's x");
    let card = shown_for(7, at(300.0, 200.0)).expect("the title").placement.preferred_origin(size);
    assert_eq!((card.x, card.y), (300.0, 200.0 + 19.0 + 4.0), "not 480 px lower, under the box");
}

#[test]
fn the_look_is_the_themes_and_never_yellow() {
    use crate::widgets::themes::UiTheme;
    let look = |theme: UiTheme, dark: bool| {
        let (mut lw, mut state) = window();
        lw.app_theme = AzString::from(theme.name());
        state.mode = if dark { DarkLightMode::Dark } else { DarkLightMode::Light };
        lw.tooltip_look(&state, &SystemStyle::default())
    };
    let luma = |color: ColorU| {
        (u32::from(color.r) * 3 + u32::from(color.g) * 6 + u32::from(color.b)) / 10
    };
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        for dark in [false, true] {
            let look = look(theme, dark);
            assert_eq!(look.background.a, 255);
            assert!(luma(look.background) < 80, "{theme:?} {dark}: {look:?}");
            assert!(luma(look.text) > 200, "{theme:?} {dark}: readable on it: {look:?}");
            assert!(look.radius >= 3.0 && look.shadow, "{theme:?} {dark}: {look:?}");
            assert!((11.0..=14.0).contains(&look.font_size), "{theme:?} {dark}: {look:?}");
        }
        assert_ne!(look(theme, false).border, look(theme, true).border, "{theme:?}: a rule of its own by night");
    }
    assert_ne!(look(UiTheme::Flat, false).background, look(UiTheme::Flora, false).background);
}
