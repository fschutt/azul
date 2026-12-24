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
#[derive(Default)]
struct Heard {
    drags: usize,
    double_clicks: usize,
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
            ]
            .into(),
        ),
    )
}

/// A window with the page of `page`, and the pointer going through `steps` (height, button down).
fn after(steps: &[(f32, bool)]) -> (HeadlessWindow, usize, usize) {
    extern "C" fn play(
        mut data: RefAny,
        mut info: azul_layout::timer::TimerCallbackInfo,
    ) -> azul_core::callbacks::TimerCallbackReturn {
        let base = info.callback_info.get_current_window_state().clone();
        if let Some(steps) = data.downcast_ref::<Vec<(f32, bool)>>() {
            let states: Vec<_> = steps
                .iter()
                .map(|(y, down)| {
                    let mut state = base.clone();
                    state.mouse_state.cursor_position =
                        CursorPosition::InWindow(LogicalPosition::new(200.0, *y));
                    state.mouse_state.left_down = *down;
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
    let (drags, double_clicks) = state
        .borrow_mut()
        .downcast_ref::<Heard>()
        .map(|heard| (heard.drags, heard.double_clicks))
        .expect("the page's state");
    (window, drags, double_clicks)
}

/// The system has the pointer from there on and swallows the release: the next press is a press again.
#[test]
fn a_drag_at_the_top_is_the_windows_and_leaves_no_button_down() {
    let (window, drags, _) = after(&[(10.0, false), (10.0, true), (12.0, true), (60.0, true)]);
    assert_eq!(drags, 0, "the page hears nothing of it");
    assert!(!window.common.current_window_state().mouse_state.left_down);
    let lw = window.common.layout_window.as_ref().expect("a layout window");
    assert!(lw.gesture_drag_manager.detect_drag().is_none());
    assert_eq!(lw.hover_manager.press_target(MouseButton::Left), None);

    let (_, drags, _) = after(&[(100.0, false), (100.0, true), (102.0, true), (160.0, true)]);
    assert_eq!(drags, 1, "below the strip the drag is the page's");
}

#[test]
fn a_double_click_at_the_top_zooms_the_window_once() {
    let twice = |y| [(y, false), (y, true), (y, false), (y, true), (y, false)];
    let (window, _, heard) = after(&twice(10.0));
    assert_eq!(window.common.current_window_state().flags.frame, WindowFrame::Maximized);
    assert_eq!(heard, 0, "the page hears nothing of it");

    let (window, _, heard) = after(&twice(100.0));
    assert_eq!(window.common.current_window_state().flags.frame, WindowFrame::Normal);
    assert_eq!(heard, 1, "below the strip the double click is the page's");
}
