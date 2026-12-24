//! The top of a window that draws its page behind the title bar: the shell moves the window and zooms it, and the page hears
//! nothing of it (`azul_layout::window_top`).

use azul_core::{
    callbacks::{CoreCallback, CoreCallbackData, Update},
    events::{EventFilter, HoverEventFilter, MouseButton},
    refany::OptionRefAny,
    window::{CursorPosition, WindowDecorations, WindowFrame},
};
use azul_css::system::{TitlebarGeometry, TitlebarReport};

use super::*;

/// What the page heard.
#[derive(Default, Clone, Copy)]
struct Heard {
    drags: usize,
    double_clicks: usize,
    presses: usize,
    releases: usize,
    clicks: usize,
}

/// The button that is down.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Down {
    No,
    Left,
    Right,
}

extern "C" fn on_drag(mut data: RefAny, _: azul_layout::callbacks::CallbackInfo) -> Update {
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.drags += 1;
    }
    Update::DoNothing
}

extern "C" fn on_double_click(mut data: RefAny, _: azul_layout::callbacks::CallbackInfo) -> Update {
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.double_clicks += 1;
    }
    Update::DoNothing
}

extern "C" fn on_press(mut data: RefAny, _: azul_layout::callbacks::CallbackInfo) -> Update {
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.presses += 1;
    }
    Update::DoNothing
}

extern "C" fn on_release(mut data: RefAny, _: azul_layout::callbacks::CallbackInfo) -> Update {
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.releases += 1;
    }
    Update::DoNothing
}

extern "C" fn on_click(mut data: RefAny, _: azul_layout::callbacks::CallbackInfo) -> Update {
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.clicks += 1;
    }
    Update::DoNothing
}

/// A page as high as the window that hears drags and double clicks anywhere on it.
extern "C" fn page(data: RefAny, _: LayoutCallbackInfo) -> Dom {
    let hears = |event, cb: usize| CoreCallbackData {
        event: EventFilter::Hover(event),
        callback: CoreCallback { cb, ctx: OptionRefAny::None },
        refany: data.clone(),
    };
    Dom::create_body().with_css("margin: 0px; padding: 0px;").with_child(
        Dom::create_div().with_css("width: 400px; height: 300px;").with_callbacks(
            vec![
                hears(HoverEventFilter::DragStart, on_drag as usize),
                hears(HoverEventFilter::DoubleClick, on_double_click as usize),
                hears(HoverEventFilter::LeftMouseDown, on_press as usize),
                hears(HoverEventFilter::LeftMouseUp, on_release as usize),
                hears(HoverEventFilter::Click, on_click as usize),
            ]
            .into(),
        ),
    )
}

/// A window with the page of `page`, and the pointer going through `steps` (height, button).
fn after(steps: &[(f32, Down)]) -> (HeadlessWindow, Heard) {
    extern "C" fn play(
        mut data: RefAny,
        mut info: azul_layout::timer::TimerCallbackInfo,
    ) -> azul_core::callbacks::TimerCallbackReturn {
        let base = info.callback_info.get_current_window_state().clone();
        if let Some(steps) = data.downcast_ref::<Vec<(f32, Down)>>() {
            let states: Vec<_> = steps
                .iter()
                .map(|(y, down)| {
                    let mut state = base.clone();
                    state.mouse_state.cursor_position =
                        CursorPosition::InWindow(LogicalPosition::new(200.0, *y));
                    state.mouse_state.left_down = *down == Down::Left;
                    state.mouse_state.right_down = *down == Down::Right;
                    state
                })
                .collect();
            info.callback_info.queue_window_state_sequence(states.into());
        }
        azul_core::callbacks::TimerCallbackReturn::terminate_unchanged()
    }

    let state = Arc::new(RefCell::new(RefAny::new(Heard::default())));
    let mut window = make_window_with(&state, page);
    window
        .common
        .update_window_state(event::WindowStateSource::App, |ws| {
            ws.flags.decorations = WindowDecorations::NoTitle;
        });
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();
    window.common.layout_window.as_mut().expect("a layout window").drawn_titlebar =
        TitlebarReport::Measured(TitlebarGeometry { height: 28.0, left: 78.0, right: 0.0 });
    window.start_timer(
        azul_core::task::TimerId::unique().id,
        azul_layout::timer::Timer::create(
            RefAny::new(steps.to_vec()),
            play as azul_layout::timer::TimerCallbackType,
            azul_core::task::GetSystemTimeCallback { cb: azul_core::task::get_system_time_libstd },
        ),
    );
    for _ in 0..4 {
        window.pump_once(true);
    }
    let heard = *state.borrow_mut().downcast_ref::<Heard>().expect("the page's state");
    (window, heard)
}

/// The system has the pointer from there on and swallows the release. What was pressed gets one all the same, without a
/// click, and the next press is a press again.
#[test]
fn a_drag_at_the_top_is_the_windows_and_leaves_no_button_down() {
    let drag = |y: f32| [(y, Down::No), (y, Down::Left), (y + 2.0, Down::Left), (y + 50.0, Down::Left)];
    let (window, heard) = after(&drag(10.0));
    assert_eq!(heard.drags, 0, "the page hears nothing of it");
    assert_eq!((heard.presses, heard.releases, heard.clicks), (1, 1, 0));
    assert!(!window.common.current_window_state().mouse_state.left_down);
    let lw = window.common.layout_window.as_ref().expect("a layout window");
    assert!(lw.gesture_drag_manager.detect_drag().is_none());
    assert_eq!(lw.hover_manager.press_target(MouseButton::Left), None);
    assert!(lw.pointer_capture.is_none(), "nobody holds the pointer");

    let (_, heard) = after(&drag(100.0));
    assert_eq!((heard.drags, heard.releases), (1, 0), "below the strip the drag is the page's");
}

/// A hand that trembles with the right button down asks for the menu and not for a move.
#[test]
fn only_the_primary_button_moves_and_zooms_the_window() {
    let (window, _) = after(&[(10.0, Down::No), (10.0, Down::Right), (12.0, Down::Right), (24.0, Down::Right)]);
    assert!(window.common.current_window_state().mouse_state.right_down, "nobody took the pointer");

    let twice = |first, second| [(10.0, Down::No), (10.0, first), (10.0, Down::No), (10.0, second), (10.0, Down::No)];
    for (first, second) in [(Down::Right, Down::Right), (Down::Left, Down::Right)] {
        let (window, heard) = after(&twice(first, second));
        assert_eq!(window.common.current_window_state().flags.frame, WindowFrame::Normal);
        assert_eq!(heard.double_clicks, 0);
    }
}

#[test]
fn a_double_click_at_the_top_zooms_the_window_once() {
    let twice = |y| [(y, Down::No), (y, Down::Left), (y, Down::No), (y, Down::Left), (y, Down::No)];
    let (window, heard) = after(&twice(10.0));
    assert_eq!(window.common.current_window_state().flags.frame, WindowFrame::Maximized);
    assert_eq!(heard.double_clicks, 0, "the page hears nothing of it");

    let (window, heard) = after(&twice(100.0));
    assert_eq!(window.common.current_window_state().flags.frame, WindowFrame::Normal);
    assert_eq!(heard.double_clicks, 1, "below the strip the double click is the page's");
}
