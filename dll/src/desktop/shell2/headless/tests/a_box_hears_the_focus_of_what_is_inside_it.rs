//! `FocusIn` and `FocusOut` say that the focus came into an element or one inside it, or left it. A form that saves when
//! the person leaves it listens on its box, and the focus is on a field in the box. The box was not told.

use azul_core::{
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::TabIndex,
    events::{EventFilter, FocusEventFilter},
    window::VirtualKeyCode,
};
use azul_layout::callbacks::CallbackInfo;

use super::*;

/// What the app heard, in its order.
struct Heard(Vec<&'static str>);

fn hears(data: &mut RefAny, what: &'static str) -> Update {
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.0.push(what);
    }
    Update::DoNothing
}

extern "C" fn box_in(mut data: RefAny, _info: CallbackInfo) -> Update {
    hears(&mut data, "box in")
}

extern "C" fn box_out(mut data: RefAny, _info: CallbackInfo) -> Update {
    hears(&mut data, "box out")
}

extern "C" fn box_received(mut data: RefAny, _info: CallbackInfo) -> Update {
    hears(&mut data, "box received")
}

extern "C" fn box_lost(mut data: RefAny, _info: CallbackInfo) -> Update {
    hears(&mut data, "box lost")
}

extern "C" fn field_in(mut data: RefAny, _info: CallbackInfo) -> Update {
    hears(&mut data, "field in")
}

extern "C" fn field_out(mut data: RefAny, mut info: CallbackInfo) -> Update {
    info.stop_propagation();
    hears(&mut data, "field out")
}

/// `body > [box > [first, second], outside]`: three elements that Tab walks through. The second field keeps its FocusOut
/// to itself.
extern "C" fn page(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    type Hears = extern "C" fn(RefAny, CallbackInfo) -> Update;
    let on = |event: FocusEventFilter, cb: Hears| CoreCallbackData {
        event: EventFilter::Focus(event),
        callback: CoreCallback { cb: cb as usize, ctx: azul_core::refany::OptionRefAny::None },
        refany: data.clone(),
    };
    let field = || Dom::create_div().with_css("height: 20px;").with_tab_index(TabIndex::Auto);
    let around = vec![
        on(FocusEventFilter::FocusIn, box_in),
        on(FocusEventFilter::FocusOut, box_out),
        on(FocusEventFilter::FocusReceived, box_received),
        on(FocusEventFilter::FocusLost, box_lost),
    ];
    let second = vec![on(FocusEventFilter::FocusIn, field_in), on(FocusEventFilter::FocusOut, field_out)];
    Dom::create_body()
        .with_child(
            Dom::create_div()
                .with_callbacks(around.into())
                .with_child(field())
                .with_child(field().with_callbacks(second.into())),
        )
        .with_child(field())
}

#[test]
fn a_box_hears_that_the_focus_came_into_it_and_left_it() {
    let app = Arc::new(RefCell::new(RefAny::new(Heard(Vec::new()))));
    let mut window = make_window_sized(&app, page, 400.0, 300.0);
    window.regenerate_layout().expect("the page");
    let mut tab = || {
        step(&mut window, HeadlessEvent::KeyDown { virtual_keycode: VirtualKeyCode::Tab });
        step(&mut window, HeadlessEvent::KeyUp { virtual_keycode: VirtualKeyCode::Tab });
        let mut app = app.borrow_mut();
        let mut heard = app.downcast_mut::<Heard>().expect("the app");
        std::mem::take(&mut heard.0)
    };
    assert_eq!(tab(), ["box in"], "to the first field: it has no callback of its own");
    assert_eq!(tab(), ["box out", "field in", "box in"], "to the second one: the field before the box around it");
    assert_eq!(tab(), ["field out"], "out of the box: the field stops the event before it reaches the box");
}
