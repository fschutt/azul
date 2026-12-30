//! The choices of the setting and what the system is asked for.

use azul::app::{ServiceKind, ServiceSupport};

use super::{choices, InBackground, CHECK_MINUTES};

#[test]
fn a_choice_is_kept_as_it_was_made_and_anything_else_is_off() {
    for choice in [InBackground::Off, InBackground::Checks, InBackground::Always] {
        assert_eq!(InBackground::parse(Some(choice.value())), choice);
    }
    for nothing in [None, Some(""), Some("ALWAYS"), Some("on")] {
        assert_eq!(InBackground::parse(nothing), InBackground::Off, "{nothing:?}");
    }
}

#[test]
fn a_system_offers_what_it_can_do_and_a_desktop_has_no_row() {
    assert!(choices(ServiceSupport::NotNeeded).is_empty());
    assert!(choices(ServiceSupport::Unavailable).is_empty());
    assert!(!choices(ServiceSupport::PeriodicOnly).contains(&InBackground::Always));
    assert_eq!(choices(ServiceSupport::Full), [InBackground::Off, InBackground::Checks, InBackground::Always]);
}

#[test]
fn the_notification_has_a_name_two_lines_and_a_way_to_end_it() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    assert!(InBackground::Off.config("AzChat").is_none());
    let checks = InBackground::Checks.config("AzChat").expect("a service");
    assert_eq!((checks.kind, checks.every_minutes), (ServiceKind::Periodic, CHECK_MINUTES));
    let always = InBackground::Always.config("AzChat").expect("a service");
    assert_eq!((always.kind, always.title.as_str()), (ServiceKind::Keepalive, "AzChat"));
    assert!(!always.text.as_str().is_empty() && !always.stop.as_str().is_empty());
    for service in [checks, always] {
        assert!(!service.ended.as_str().is_empty(), "the person hears of it when the phone ends the app");
    }
}
