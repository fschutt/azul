//! An app with two windows, for example a drawing and a box of tools. The state of a gamepad, a reading of a sensor and a
//! report of a HID device come to the app once. The window that ran its pass first took them out for itself, so the other
//! one, which may be the only one that listens, did not hear of them.

use azul_core::{
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::{DomId, DomNodeId, NodeId, TabIndex},
    events::{EventFilter, WindowEventFilter},
    gamepad::{GamepadButton, GamepadId, GamepadState},
    hid::{HidDevice, HidReport},
    styled_dom::NodeHierarchyItemId,
};
use azul_layout::callbacks::CallbackInfo;

use super::*;
use crate::desktop::shell2::common::event::PlatformWindow;

/// The first byte of each report that the app heard of.
struct Heard(Vec<u8>);

extern "C" fn on_reports(mut data: RefAny, info: CallbackInfo) -> Update {
    let reports = info.get_hid_reports();
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.0.extend(reports.as_ref().iter().map(|report| report.bytes.as_ref()[0]));
    }
    Update::DoNothing
}

/// Three fields below each other. The page listens to no device.
extern "C" fn fields(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let field = || Dom::create_div().with_css("height: 20px;").with_tab_index(TabIndex::Auto);
    Dom::create_body().with_child(field()).with_child(field()).with_child(field())
}

/// The same page, and it listens for the reports of HID devices.
extern "C" fn fields_that_listen(data: RefAny, info: LayoutCallbackInfo) -> Dom {
    fields(data.clone(), info).with_callbacks(
        vec![CoreCallbackData {
            event: EventFilter::Window(WindowEventFilter::HidReport),
            callback: CoreCallback { cb: on_reports as usize, ctx: azul_core::refany::OptionRefAny::None },
            refany: data,
        }]
        .into(),
    )
}

fn of(window: &mut HeadlessWindow) -> &mut LayoutWindow {
    window.common.layout_window.as_mut().expect("the window")
}

/// Two windows of one app, laid out: the first listens to no device, the second to the HID devices.
fn two_windows(app: &Arc<RefCell<RefAny>>) -> [HeadlessWindow; 2] {
    let mut windows = [
        make_window_sized(app, fields, 400.0, 300.0),
        make_window_sized(app, fields_that_listen, 400.0, 300.0),
    ];
    let services = of(&mut windows[0]).app_services.clone();
    of(&mut windows[1]).join_app(&services);
    // A window that listens looks for the devices of this computer. The test brings its own.
    assert!(services.hid.claim_enumeration());
    for window in &mut windows {
        window.regenerate_layout().expect("the page");
    }
    windows
}

fn pass(window: &mut HeadlessWindow) {
    window.snapshot_window_state_baseline("test.device");
    let _ = window.process_window_events(0);
}

#[test]
fn the_window_that_listens_hears_a_report_that_another_window_took_first() {
    let app = Arc::new(RefCell::new(RefAny::new(Heard(Vec::new()))));
    let [mut first, mut second] = two_windows(&app);
    for byte in [7_u8, 8] {
        of(&mut first).app_services.hid.push_report(HidReport {
            device: HidDevice {
                vendor_id: 0x044f,
                product_id: 0xb10a,
                usage_page: 1,
                usage: 4,
                name: "a flight stick".into(),
                serial: "".into(),
                instance: 1,
            },
            report_id: 0,
            bytes: vec![byte].into(),
        });
        pass(&mut first);
    }
    pass(&mut second);
    let mut app = app.borrow_mut();
    assert_eq!(app.downcast_ref::<Heard>().expect("the app").0, [7, 8]);
}

/// Every window gets the presses of the direction buttons now. They move the focus only in the window with the keyboard.
#[test]
fn a_direction_button_moves_the_focus_in_the_window_with_the_keyboard_alone() {
    let app = Arc::new(RefCell::new(RefAny::new(Heard(Vec::new()))));
    let mut windows = two_windows(&app);
    windows[1].common.update_unsynced_state(|ws| ws.window_focused = false);
    // The first field, body > field.
    let field = |number: usize| Some(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(number))),
    });
    for window in &mut windows {
        pass(window);
        of(window).focus_manager.set_focused_node(field(1));
    }
    let press = |windows: &mut [HeadlessWindow; 2], buttons: u32| {
        let state = GamepadState { id: GamepadId { id: 1 }, connected: true, buttons, ..GamepadState::default() };
        of(&mut windows[0]).app_services.gamepad.push(state);
    };
    let down = GamepadButton::DPadDown.bit();
    let focus = |windows: &mut [HeadlessWindow; 2]| {
        let [first, second] = windows;
        [of(first), of(second)].map(|lw| lw.focus_manager.get_focused_node().copied())
    };

    press(&mut windows, down);
    windows.iter_mut().for_each(pass);
    assert_eq!(focus(&mut windows), [field(2), field(1)], "the second window has no keyboard");

    // A press that the second window has not read when it gets the keyboard was not for it.
    press(&mut windows, 0);
    press(&mut windows, down);
    pass(&mut windows[0]);
    windows[1].snapshot_window_state_baseline("test.focus");
    windows[1].common.update_unsynced_state(|ws| ws.window_focused = true);
    let _ = windows[1].process_window_events(0);
    assert_eq!(focus(&mut windows), [field(3), field(1)]);

    press(&mut windows, 0);
    press(&mut windows, down);
    pass(&mut windows[1]);
    assert_eq!(focus(&mut windows)[1], field(2), "it has the keyboard now");
}
