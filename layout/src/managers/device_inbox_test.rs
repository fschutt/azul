use azul_core::{gamepad::GamepadId, sensors::SensorKind};
use rust_fontconfig::FcFontCache;

use super::*;
use crate::{managers::permission::PermissionQuality, window::LayoutWindow};

fn window_of(services: &AppServices) -> LayoutWindow {
    let mut window = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    window.join_app(services);
    window
}

fn pad(buttons: u32) -> GamepadState {
    GamepadState {
        id: GamepadId { id: 1 },
        connected: true,
        buttons,
        ..GamepadState::default()
    }
}

fn buttons(reports: &DeviceReports) -> Vec<u32> {
    reports.gamepads.iter().map(|state| state.buttons).collect()
}

fn stick() -> HidDevice {
    HidDevice {
        vendor_id: 1,
        product_id: 2,
        usage_page: 1,
        usage: 4,
        name: "a flight stick".into(),
        serial: "".into(),
        instance: 1,
    }
}

#[test]
fn every_window_of_an_app_reads_every_report_once() {
    let services = AppServices::new();
    let (first, second) = (window_of(&services), window_of(&services));
    let of_another_app = window_of(&AppServices::new());
    services.gamepad.push(pad(1));
    first.app_services.hand_out_device_reports();
    services.gamepad.push(pad(3));
    second.app_services.hand_out_device_reports();

    assert_eq!(buttons(&first.device_inbox.take()), [1, 3]);
    assert_eq!(buttons(&second.device_inbox.take()), [1, 3]);
    assert_eq!(first.device_inbox.take(), DeviceReports::default(), "read once");
    assert_eq!(of_another_app.device_inbox.take(), DeviceReports::default());
}

#[test]
fn reports_of_every_kind_reach_the_window_that_did_not_ask_for_them() {
    let services = AppServices::new();
    let (first, second) = (window_of(&services), window_of(&services));
    let report = HidReport { device: stick(), report_id: 7, bytes: vec![1, 2].into() };
    let error = LocationError { code: 3, message: "no signal".into() };
    let fix = LocationFix {
        latitude_deg: 52.5,
        longitude_deg: 13.4,
        accuracy_m: 5.0,
        altitude_m: 34.0,
        altitude_accuracy_m: 1.0,
        heading_deg: 0.0,
        speed_mps: 0.0,
        timestamp_ms: 1,
    };
    let reading = SensorReading { kind: SensorKind::Gravity, x: 0.0, y: 0.0, z: 9.8, timestamp_ms: 1 };
    let answer = (Capability::Camera, PermissionState::Granted(PermissionQuality::Full));
    services.hid.push_report(report.clone());
    services.hid.set_devices(vec![stick()]);
    services.geolocation.push_fix(fix);
    services.sensors.push_reading(reading);
    services.geolocation.push_error(error.clone());
    services.sensors.push_proximity(Proximity::Near);
    services.permission.push(answer);
    first.app_services.hand_out_device_reports();

    let read = second.device_inbox.take();
    assert_eq!(read.hid_reports, [report]);
    assert_eq!(read.hid_devices, Some(vec![stick()]));
    assert_eq!(read.fixes, [fix]);
    assert_eq!(read.readings, [reading]);
    assert_eq!(read.location_errors, [error]);
    assert_eq!(read.proximity, Some(Proximity::Near));
    assert_eq!(read.permissions, [answer]);
}

#[test]
fn a_window_that_opens_later_knows_the_devices_and_none_of_the_old_reports() {
    let services = AppServices::new();
    let first = window_of(&services);
    services.hid.set_devices(vec![stick()]);
    services.gamepad.push(pad(1));
    first.app_services.hand_out_device_reports();
    let read = window_of(&services).device_inbox.take();
    assert_eq!(read.hid_devices, Some(vec![stick()]));
    assert_eq!(buttons(&read), Vec::<u32>::new());
}

#[test]
fn a_window_that_sleeps_keeps_the_newest_reports_and_a_closed_one_keeps_none() {
    let services = AppServices::new();
    let (sleeps, closes) = (window_of(&services), window_of(&services));
    drop(closes);
    let count = u32::try_from(MOST_WAITING).expect("a small number") + 5;
    for buttons in 0..count {
        services.gamepad.push(pad(buttons));
        services.hand_out_device_reports();
    }
    let read = buttons(&sleeps.device_inbox.take());
    assert_eq!((read.len(), read.first(), read.last()), (MOST_WAITING, Some(&5), Some(&(count - 1))));
    assert_eq!(lock(&services.device_inboxes.0).windows.len(), 1, "the closed window is forgotten");
}
