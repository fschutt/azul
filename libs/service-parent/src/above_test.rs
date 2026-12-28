use super::*;

fn shell() -> Facts {
    Facts { own: 500, parent: Some(400), ..Facts::default() }
}

#[cfg(target_os = "linux")]
#[test]
fn a_service_of_systemd_has_a_manager() {
    assert_eq!(above(&Facts { parent: Some(1), systemd_pid: Some("500".into()), invocation: true, ..shell() }), Above::Manager);
    // The unit hides the other processes (ProtectProc=invisible), so the name of the one above cannot be read.
    assert_eq!(above(&Facts { parent: Some(1), watchdog_pid: Some("500".into()), invocation: true, ..shell() }), Above::Manager);
    assert_eq!(above(&Facts { parent: Some(1), invocation: true, parent_is_systemd: true, ..shell() }), Above::Manager);
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_that_a_service_starts_has_none() {
    // All variables of the service are inherited: they name the service and not this process.
    let below = Facts { systemd_pid: Some("400".into()), watchdog_pid: Some("400".into()), invocation: true, ..shell() };
    assert_eq!(above(&below), Above::Nobody);
    // The one that started it has ended, and systemd is the parent of what is left.
    assert_eq!(above(&Facts { parent: Some(1), parent_is_systemd: true, ..below }), Above::Nobody);
    assert_eq!(above(&Facts { parent: Some(1), parent_is_systemd: true, ..shell() }), Above::Nobody);
}

#[cfg(target_os = "macos")]
#[test]
fn a_service_of_launchd_has_a_manager() {
    let label = |text: &str| Some(text.to_string());
    assert_eq!(above(&Facts { parent: Some(1), launchd_label: label("io.azlin.azci-listener"), ..shell() }), Above::Manager);
    assert_eq!(above(&Facts { parent: Some(1), launchd_label: label("0"), ..shell() }), Above::Nobody);
    assert_eq!(above(&Facts { launchd_label: label("io.azlin.azci-listener"), ..shell() }), Above::Nobody);
}

#[test]
fn a_shell_starts_nothing_again() {
    assert_eq!(above(&shell()), Above::Nobody);
}

#[cfg(windows)]
#[test]
fn a_service_of_windows_has_a_manager() {
    assert_eq!(above(&Facts { parent_is_service_manager: true, ..shell() }), Above::Manager);
    // the test was started by a program, and not by the service manager
    let here = Facts::here();
    assert!(here.parent.is_some() && !here.parent_is_service_manager, "{here:?}");
}
