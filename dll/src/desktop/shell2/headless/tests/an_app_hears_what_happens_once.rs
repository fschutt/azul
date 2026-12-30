//! What happens once reaches the app once, when it happens, and its callback can read what it was: each step of an input
//! method, and how far a locked pointer moved. The Linux and Windows shells entered a step of a composition and left the
//! app to hear of it with the next event; the text that was committed and the raw motion were gone before the callback ran.
//! The reports of a flight stick came into the window, and no event told the app that they were there.

use azul_core::{
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::AttributeType,
    events::{EventFilter, FocusEventFilter, ProcessEventResult, WindowEventFilter},
};
use azul_layout::callbacks::CallbackInfo;

use super::*;
use crate::desktop::shell2::common::event::PlatformWindow;

/// What the app heard, in its order.
struct Heard(Vec<String>);

fn hears(data: &mut RefAny, what: String) -> Update {
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.0.push(what);
    }
    Update::DoNothing
}

fn composed(info: &CallbackInfo) -> String {
    info.get_composition_text().map_or_else(|| "-".to_string(), |text| text.as_str().to_string())
}

extern "C" fn on_start(mut data: RefAny, info: CallbackInfo) -> Update {
    hears(&mut data, format!("start {}", composed(&info)))
}

extern "C" fn on_update(mut data: RefAny, info: CallbackInfo) -> Update {
    hears(&mut data, format!("update {}", composed(&info)))
}

extern "C" fn on_end(mut data: RefAny, info: CallbackInfo) -> Update {
    hears(&mut data, format!("end {}", composed(&info)))
}

extern "C" fn on_motion(mut data: RefAny, info: CallbackInfo) -> Update {
    let motion = info
        .get_raw_mouse_motion()
        .into_option()
        .map_or_else(|| "-".to_string(), |m| format!("{} {}", m.dx, m.dy));
    hears(&mut data, format!("moved {motion}"))
}

/// How many reports it reads, and the bytes of the first.
extern "C" fn on_reports(mut data: RefAny, info: CallbackInfo) -> Update {
    let reports = info.get_hid_reports();
    let first = reports.as_ref().first().map_or_else(Vec::new, |report| report.bytes.as_ref().to_vec());
    hears(&mut data, format!("{} reports, {first:?}", reports.as_ref().len()))
}

/// `body > editor > "abc"`; the caret stands in the editor from the start.
extern "C" fn page(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    type Hears = extern "C" fn(RefAny, CallbackInfo) -> Update;
    let on = |event: EventFilter, cb: Hears| CoreCallbackData {
        event,
        callback: CoreCallback { cb: cb as usize, ctx: azul_core::refany::OptionRefAny::None },
        refany: data.clone(),
    };
    let callbacks = vec![
        on(EventFilter::Focus(FocusEventFilter::CompositionStart), on_start),
        on(EventFilter::Focus(FocusEventFilter::CompositionUpdate), on_update),
        on(EventFilter::Focus(FocusEventFilter::CompositionEnd), on_end),
        on(EventFilter::Window(WindowEventFilter::RawMouseMotion), on_motion),
        on(EventFilter::Window(WindowEventFilter::HidReport), on_reports),
    ];
    Dom::create_body().with_child(
        Dom::create_div()
            .with_contenteditable(true)
            .with_attribute(AttributeType::Autofocus)
            .with_callbacks(callbacks.into())
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("abc")),
    )
}

/// The page, laid out, and what its app heard since the last question.
fn opened() -> (HeadlessWindow, Arc<RefCell<RefAny>>) {
    let app = Arc::new(RefCell::new(RefAny::new(Heard(Vec::new()))));
    let mut window = make_window_sized(&app, page, 400.0, 300.0);
    // The page listens for reports, so the window would look for the devices of this computer. The tests bring their own.
    assert!(window.common.layout_window.as_ref().is_some_and(|lw| lw.app_services.hid.claim_enumeration()));
    window.regenerate_layout().expect("the page");
    let caret = window
        .common
        .layout_window
        .as_ref()
        .is_some_and(|lw| lw.text_edit_manager.has_active_editing());
    assert!(caret, "premise: the caret stands in the editor");
    (window, app)
}

fn heard(app: &Arc<RefCell<RefAny>>) -> Vec<String> {
    let mut app = app.borrow_mut();
    let mut heard = app.downcast_mut::<Heard>().expect("the app");
    std::mem::take(&mut heard.0)
}

#[test]
fn an_app_hears_every_step_of_an_input_method_when_it_happens() {
    let (mut window, app) = opened();
    let composes = |window: &mut HeadlessWindow, text: &str| {
        let caret = i32::try_from(text.len()).expect("a short text");
        let _ = window.process_input_method_step("test.composes", |lw| lw.ime_set_preedit(text.to_string(), caret, caret));
    };
    composes(&mut window, "n");
    assert_eq!(heard(&app), ["start n"]);
    composes(&mut window, "ni");
    assert_eq!(heard(&app), ["update ni"]);
    let _ = window.process_input_method_step("test.commits", |lw| assert!(lw.ime_commit("\u{4f60}")));
    assert_eq!(heard(&app), ["end \u{4f60}"], "the callback reads what was committed");

    composes(&mut window, "x");
    composes(&mut window, "");
    assert_eq!(heard(&app), ["start x", "end -"], "a composition that is called off has no text");

    // An input method that is on says "nothing composed" after every letter: no pass for it.
    let told = window.process_input_method_step("test.nothing", |lw| lw.ime_cancel());
    assert_eq!((told, heard(&app)), (ProcessEventResult::DoNothing, Vec::new()));
}

#[test]
fn the_callback_of_a_locked_pointers_motion_reads_how_far_it_was() {
    let (mut window, app) = opened();
    for (dx, dy) in [(3.0, -4.0), (1.0, 0.0)] {
        window.snapshot_window_state_baseline("test.raw_motion");
        if let Some(lw) = window.common.layout_window.as_mut() {
            lw.device_event_manager.note_raw_motion(dx, dy, 1);
        }
        let _ = window.process_window_events(0);
        assert_eq!(heard(&app), [format!("moved {dx} {dy}")]);
    }
    let _ = window.process_window_events(0);
    assert_eq!(heard(&app), Vec::<String>::new(), "a motion is told once");
}

#[test]
fn the_reports_of_a_flight_stick_are_told_once_and_the_callback_reads_all_of_them() {
    use azul_core::hid::{HidDevice, HidReport};
    let (mut window, app) = opened();
    let report = |byte: u8| HidReport {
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
        bytes: vec![byte, 2].into(),
    };
    let mut pass = |bytes: &[u8]| {
        window.snapshot_window_state_baseline("test.hid");
        for byte in bytes {
            window.common.layout_window.as_ref().expect("the window").app_services.hid.push_report(report(*byte));
        }
        let _ = window.process_window_events(0);
        heard(&app)
    };
    assert_eq!(pass(&[7, 8]), ["2 reports, [7, 2]"], "one event for what came since the last pass");
    assert_eq!(pass(&[]), Vec::<String>::new(), "a report is told once");
    assert_eq!(pass(&[9]), ["1 reports, [9, 2]"], "the callback does not read the old ones again");
}

#[test]
fn a_window_that_listens_for_reports_looks_for_them_without_any_other_event() {
    use crate::desktop::shell2::common::capability_pump::{desired_interval_ms, HID_INTERVAL_MS};
    let (window, _app) = opened();
    assert_eq!(window.common.layout_window.as_ref().and_then(desired_interval_ms), Some(HID_INTERVAL_MS));
}
