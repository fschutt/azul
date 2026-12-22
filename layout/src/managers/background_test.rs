//! What an app asked for in the background, and what the shell hears of it.

use azul_core::background::{ServiceConfig, ServiceKind, ServiceSupport};

use super::BackgroundService;

fn on_a_phone(support: ServiceSupport) -> BackgroundService {
    let service = BackgroundService::default();
    service.set_support(support);
    service
}

fn keepalive() -> ServiceConfig {
    ServiceConfig::keepalive("Azlin Chat".into(), "Waits for messages".into(), "Stop".into())
}

#[test]
fn the_shell_hears_of_each_change_once() {
    let service = on_a_phone(ServiceSupport::Full);
    let shell = service.clone();
    assert_eq!(shell.take_change(), None);
    assert!(service.start(keepalive()));
    assert_eq!(shell.take_change(), Some(Some(keepalive())));
    assert_eq!(shell.take_change(), None);
    assert!(service.start(keepalive()), "the same again");
    assert_eq!(shell.take_change(), None, "is no change");
    service.stop();
    service.stop();
    assert_eq!(shell.take_change(), Some(None));
    assert_eq!((shell.take_change(), service.wanted()), (None, None));
}

#[test]
fn a_system_that_only_wakes_an_app_takes_a_keepalive_as_that() {
    let service = on_a_phone(ServiceSupport::PeriodicOnly);
    assert!(service.start(keepalive()));
    assert_eq!(service.wanted().map(|w| w.kind), Some(ServiceKind::Periodic));
}

#[test]
fn a_desktop_and_a_system_that_gives_no_time_say_so() {
    let desktop = BackgroundService::default();
    assert_eq!(desktop.support(), ServiceSupport::NotNeeded);
    for system in [desktop, on_a_phone(ServiceSupport::Unavailable)] {
        assert!(!system.start(keepalive()));
        assert_eq!(system.take_change(), None, "the shell never hears of what it cannot do");
    }
}

#[test]
fn the_pause_and_the_lines_have_limits() {
    let service = on_a_phone(ServiceSupport::Full);
    for (asked, kept) in [(0, 15), (1, 15), (15, 15), (60, 60), (u32::MAX, 1440)] {
        assert!(service.start(ServiceConfig::periodic(asked)));
        assert_eq!(service.wanted().map(|w| w.every_minutes), Some(kept), "{asked} minutes");
    }
    let mut long = keepalive();
    long.text = "ü".repeat(5000).into();
    assert!(service.start(long));
    assert_eq!(service.wanted().map(|w| w.text.as_str().chars().count()), Some(200));
}
