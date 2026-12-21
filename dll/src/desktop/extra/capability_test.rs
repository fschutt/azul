use super::*;

fn notifications(available: bool, backend: &str) -> PlatformCapability {
    PlatformCapability {
        available,
        backend: AzString::from(backend.to_string()),
        reason: AzString::from(if available { "" } else { "no server" }.to_string()),
    }
}

/// Verifies `scheduled_notifications` is true only for backends that persist delivery times
/// across process exit (`UNUserNotificationCenter`, WinRT toast and Android's alarms), not
/// process-local timers.
#[test]
fn scheduled_notifications_capability_says_whether_the_backend_can_schedule() {
    let can = |os: &str, backend: &str| {
        scheduling_of(os, notifications(true, backend), OsAlarms::None).available
    };
    assert!(can("macos", "UNUserNotificationCenter"));
    assert!(can("ios", "UNUserNotificationCenter"));
    assert!(can("windows", "WinRT toast (AppUserModelID azul.app)"));
    assert!(!can("windows", "Shell_NotifyIconW balloon (NIF_INFO)"));
    assert!(!can("linux", "org.freedesktop.Notifications (D-Bus)"));
    assert!(!can("linux", "org.freedesktop.portal.Notification (Flatpak)"));
    assert!(
        !can("android", "NotificationManager (AzulNotifications.java)"),
        "an APK whose manifest has no alarm receiver"
    );

    // Held, not scheduled: the reason says so.
    let held = scheduling_of(
        "linux",
        notifications(true, "org.freedesktop.Notifications (D-Bus)"),
        OsAlarms::None,
    );
    assert!(held.reason.as_str().contains("while"), "{:?}", held.reason);

    // No notifications at all: no scheduling, for the same reason.
    let none = scheduling_of(
        "macos",
        notifications(false, "UNUserNotificationCenter"),
        OsAlarms::None,
    );
    assert!(!none.available);
    assert_eq!(none.reason.as_str(), "no server");
}

#[test]
fn android_says_whether_its_alarms_are_to_the_minute() {
    let of = |available, alarms| {
        scheduling_of("android", notifications(available, "NotificationManager"), alarms)
    };
    let exact = of(true, OsAlarms::Exact);
    assert!(exact.available && exact.reason.as_str().is_empty(), "{exact:?}");
    let late = of(true, OsAlarms::Inexact);
    assert!(late.available && late.reason.as_str().contains("late"), "{late:?}");
    assert!(!of(false, OsAlarms::Exact).available, "notifications are switched off");
}

/// The systems a backend folder has a file for (`desktop.rs`: the three desktops, `apple.rs` of
/// the gamepads: iOS).
fn systems_with_a_backend(folder: &str) -> Vec<&'static str> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/desktop/extra")
        .join(folder);
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        match entry.unwrap().file_name().to_str().unwrap() {
            "linux.rs" => found.push("linux"),
            "macos.rs" => found.push("macos"),
            "windows.rs" => found.push("windows"),
            "android.rs" => found.push("android"),
            "ios.rs" | "apple.rs" => found.push("ios"),
            "desktop.rs" => found.extend(["linux", "macos", "windows"]),
            _ => {}
        }
    }
    found
}

/// Screen capture on Windows and gamepads on iOS were built, and still reported as missing: the
/// apps hid their buttons.
#[test]
fn a_system_with_a_backend_is_not_reported_as_missing_one() {
    let systems = ["linux", "macos", "windows", "android", "ios"];
    type Row = fn(&str) -> PlatformCapability;
    let rows: [(&str, Row); 2] = [
        ("screencap", |os| screen_capture_of(os, || true)),
        ("gamepad", gamepad_of),
    ];
    for (folder, row) in rows {
        let built = systems_with_a_backend(folder);
        assert!(!built.is_empty(), "{folder}");
        for os in systems {
            let said = row(os);
            assert_eq!(said.available, built.contains(&os), "{folder} on {os}: {said:?}");
        }
    }
    assert!(!screen_capture_of("macos", || false).available, "a Mac before 12.3");
}
