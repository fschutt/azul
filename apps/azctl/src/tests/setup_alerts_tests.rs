//! The alerts screen without a window: the channels are secrets the status reports, a silence
//! matches something and says why, every alert type of the library has words.

use super::*;
use crate::setup::StepState;

#[test]
fn the_channels_are_secrets_the_status_reports_and_take_https_addresses() {
    for x in &CHANNELS {
        assert!(azctl::api::KNOWN_SECRETS.contains(&x.key), "{}", x.key);
        assert_eq!(x.shape, Shape::Https);
        assert!(x.hidden, "a webhook's address is a capability: {}", x.key);
    }
    assert!(find("watcher.discord_webhook").is_some());
}

#[test]
fn the_alerts_line_needs_a_channel_that_reaches_the_operator() {
    let _words = crate::l10n::in_english();
    assert_eq!(channels_status(false, false, true).state, StepState::ToDo, "a dead man's switch alone tells nobody what broke");
    assert_eq!(channels_status(true, false, false).state, StepState::Done);
    assert_eq!(channels_status(false, true, true).state, StepState::Done);
}

#[test]
fn a_silence_matches_something_says_why_and_is_a_typed_call() {
    let _words = crate::l10n::in_english();
    assert!(silence_of("", "", "", "2h", "maintenance").is_err(), "a silence of everything");
    assert!(silence_of("disk-failed", "", "", "2h", " ").is_err(), "no reason");
    assert!(silence_of("", "seven", "", "2h", "x").is_err());
    let call = silence_of("disk-failed", "n7", "", "14d", " swapping the disk ").expect("a silence");
    assert_eq!(
        call,
        SetupCall::SilenceAdd {
            matchers: vec!["alert=disk-failed".to_string(), "node=7".to_string()],
            duration: "14d".to_string(),
            reason: "swapping the disk".to_string(),
        }
    );
    let words = call.args();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    assert_eq!(SetupCall::of_args(&words[1..]), Some(call.clone()));
    assert_eq!(DURATIONS.last().map(|d| d.0), Some("90d"), "a silence lasts at most 90 days");
}

#[test]
fn every_alert_type_of_the_library_has_words_in_english_and_german() {
    for lang in ["en-US", "de-DE"] {
        let _words = azul_appkit::l10n::keep(&crate::l10n::sources());
        let _words = azul_appkit::l10n::set_locale(lang);
        for r in azctl::api::alert_rules() {
            assert_ne!(class_words(&r.class), r.class, "{lang}: {} has no words", r.class);
        }
    }
}
