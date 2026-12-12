use azul_forge::{http::RateState, time::parse_iso8601_ms, transport::TransportKind};

use super::*;
use crate::l10n::in_english;

const NOW: i64 = 1_800_000_000_000;

fn quota() -> Quota {
    Some((4812, 5000))
}

fn live(via_cli: bool) -> Source {
    Source::Live {
        host: String::from("github.com"),
        login: String::from("acme-dev"),
        via_cli,
        loaded_ms: NOW - 12_000,
        quota: quota(),
    }
}

#[test]
fn the_live_line_of_the_picture() {
    let _words = in_english();
    assert_eq!(
        live(false).text(NOW),
        "Live from github.com as acme-dev. Updated 12 s ago. 4,812 of 5,000 requests left."
    );
    assert_eq!(live(false).tone(), Tone::Ok);
}

#[test]
fn through_the_command_line_it_says_so() {
    let _words = in_english();
    assert_eq!(
        live(true).text(NOW),
        "Live from github.com through the command line as acme-dev. Updated 12 s ago. 4,812 of 5,000 requests left."
    );
}

#[test]
fn a_host_that_sent_no_numbers_gets_no_quota_sentence() {
    let _words = in_english();
    let mut source = live(false);
    if let Source::Live { quota, .. } = &mut source {
        *quota = None;
    }
    assert_eq!(source.text(NOW), "Live from github.com as acme-dev. Updated 12 s ago.");
    assert_eq!(quota_of(&RateState::default()), None);
    let half = RateState { remaining: Some(5), ..RateState::default() };
    assert_eq!(quota_of(&half), None, "one number is no quota");
}

#[test]
fn the_public_line_offers_the_sign_in() {
    let _words = in_english();
    let source = Source::Public { host: String::from("github.com"), quota: Some((57, 60)) };
    assert_eq!(
        source.text(NOW),
        "Public view of github.com. 57 of 60 requests left. Sign in for more."
    );
    let bare = Source::Public { host: String::from("github.com"), quota: None };
    assert_eq!(bare.text(NOW), "Public view of github.com. Sign in for more.");
}

#[test]
fn the_offline_line_of_the_picture() {
    let _words = in_english();
    let drained = parse_iso8601_ms("2026-12-08T09:30:00Z");
    let source = Source::Offline { host: String::from("github.com"), drained_ms: drained };
    assert_eq!(
        source.text(NOW),
        "Offline copy from this repository (refs/azlin). Last drained from github.com on 2026-12-08."
    );
    assert_eq!(source.tone(), Tone::Wait);
    let never = Source::Offline { host: String::from("github.com"), drained_ms: None };
    assert_eq!(
        never.text(NOW),
        "Offline copy from this repository (refs/azlin). Never drained from github.com."
    );
}

#[test]
fn the_warnings_say_what_to_do() {
    let _words = in_english();
    let attention = Source::NeedsAttention { host: String::from("github.com"), login: String::from("acme-dev") };
    assert_eq!(attention.text(NOW), "The sign-in of acme-dev on github.com needs your attention.");
    assert_eq!(attention.tone(), Tone::Warn);
    let limited = Source::Limited { host: String::from("github.com"), resets_in_secs: Some(601) };
    assert_eq!(limited.text(NOW), "The request limit of github.com is reached. It resets in 11 minutes.");
    let one = Source::Limited { host: String::from("github.com"), resets_in_secs: Some(5) };
    assert_eq!(one.text(NOW), "The request limit of github.com is reached. It resets in 1 minute.");
    let unknown = Source::Limited { host: String::from("github.com"), resets_in_secs: None };
    assert_eq!(unknown.text(NOW), "The request limit of github.com is reached.");
    let gone = Source::Unreachable { host: String::from("github.com"), loaded_ms: Some(NOW - 180_000) };
    assert_eq!(gone.text(NOW), "Could not reach github.com. Showing what was loaded 3 minutes ago.");
    let never = Source::Unreachable { host: String::from("github.com"), loaded_ms: None };
    assert_eq!(never.text(NOW), "Could not reach github.com.");
}

#[test]
fn a_source_is_made_from_what_a_session_knows() {
    let rate = RateState { remaining: Some(4812), limit: Some(5000), ..RateState::default() };
    let signed_in = Source::live("github.com", Some("acme-dev"), TransportKind::Http, &rate, NOW);
    assert_eq!(
        signed_in,
        Source::Live {
            host: String::from("github.com"),
            login: String::from("acme-dev"),
            via_cli: false,
            loaded_ms: NOW,
            quota: Some((4812, 5000)),
        }
    );
    assert!(matches!(
        Source::live("github.com", Some("acme-dev"), TransportKind::Cli, &rate, NOW),
        Source::Live { via_cli: true, .. }
    ));
    assert!(matches!(
        Source::live("github.com", None, TransportKind::Http, &rate, NOW),
        Source::Public { quota: Some((4812, 5000)), .. }
    ));
}
