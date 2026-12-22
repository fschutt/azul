//! A script has one clock for the whole app and moves it through the window that runs its steps. A dialog is
//! a window of its own: its fades stood still at their first frame for as long as the run lasted, and the
//! pictures of a dialog that had changed its content showed the old button as the chosen one.

use azul_core::{
    dom::{IdOrClass, NodeData, NodeType},
    task::{advance_test_clock_ms, reset_test_clock, test_clock_offset_ms},
    transient::{TransientAnchor, TransientDismiss, TransientWindowConfig},
};

use super::*;

/// What the dialog shows: the first or the second of two pages.
struct Dialog {
    second: bool,
}

/// A page with an open dialog: a box that is red on its first page and blue on its second, and fades between
/// them for 400 ms.
extern "C" fn page(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let second = data.downcast_ref::<Dialog>().is_some_and(|d| d.second);
    let color = if second { "#0000ff" } else { "#ff0000" };
    let dialog = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
        TransientWindowConfig::opened().with_anchor(TransientAnchor::Bottom).with_dismiss(TransientDismiss::None),
    )))
    .with_child(
        Dom::create_div()
            .with_ids_and_classes(vec![IdOrClass::Id("box".into())].into())
            .with_css(&format!("width: 200px; height: 100px; background: {color}; animation: background 400ms linear;")),
    );
    Dom::create_body()
        .with_css("margin: 0;")
        .with_child(Dom::create_div().with_css("height: 40px; width: 120px;").with_child(dialog))
}

fn turns(window: &mut HeadlessWindow) {
    for _ in 0..3 {
        window.pump_once(true);
        window.pump_children();
    }
}

/// How far the fade of the dialog is, from 0 to 1. `None`: there is none.
fn fade(window: &HeadlessWindow) -> Option<f32> {
    let lw = window.children.first()?.common.layout_window.as_ref()?;
    lw.css_transitions.iter().map(|t| t.t).reduce(f32::min)
}

fn owner_waits(window: &HeadlessWindow) -> bool {
    window.common.layout_window.as_ref().is_some_and(|lw| lw.transient_windows.surfaces_move())
}

#[test]
fn a_fade_in_a_dialog_goes_on_with_the_clock_of_the_script_and_its_owner_waits_for_it() {
    reset_test_clock();
    let state = Arc::new(RefCell::new(RefAny::new(Dialog { second: false })));
    let mut window = make_window_sized(&state, page, 800.0, 600.0);
    window.common.scripted_animation_clock = true;
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();
    turns(&mut window);
    assert_eq!(window.children.len(), 1, "premise: the dialog is a window of its own");
    window.children[0].common.scripted_animation_clock = true;
    turns(&mut window);
    assert_eq!((fade(&window), owner_waits(&window)), (None, false), "at rest");

    state.borrow_mut().downcast_mut::<Dialog>().expect("the state of the app").second = true;
    window.common.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
    window.regenerate_layout().expect("a pass");
    let _ = window.common.take_regeneration();
    turns(&mut window);
    let start = fade(&window).expect("premise: the box of the dialog fades");
    assert!(start < 0.1, "no wall clock in a scripted run: {start}");
    assert!(owner_waits(&window), "the owner is not at rest");

    let _ = advance_test_clock_ms(200);
    turns(&mut window);
    let half = fade(&window).expect("half way");
    assert!((0.4..0.6).contains(&half), "200 of 400 ms: {half}");

    let _ = advance_test_clock_ms(300);
    turns(&mut window);
    assert_eq!((fade(&window), owner_waits(&window)), (None, false), "the fade is over at {} ms", test_clock_offset_ms());
    reset_test_clock();
}
