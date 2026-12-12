//! A monthly plan whose renewal the bank wants confirmed: the banner's words follow the contract's
//! unpaid clock, the asking has a pace, a look that gets no answer keeps what the window knew, and
//! the page link of the payer is never printed. No window.

use azcloud_kit::azlin_contract::{ActionAnswer, ActionKind, PageUrl, Rfc3339};
use azul_appkit::l10n::{keep, set_locale, t_phrase, Arg};

use crate::l10n::sources;
use crate::renewals::{
    action_move, ask_due, confirm_phrase, keep_known_action, page_is_openable, page_to_open,
    ActionMove, RenewalSeen, ASK_IDLE_SECS, ASK_WAITING_SECS,
};

const DAY: u64 = 86_400;
const PAGE: &str = "https://invoice.stripe.com/i/acct_1/test_secretsecretsecret";

/// 2026-12-01 00:00 UTC: the end of the paid period in these tests.
fn until() -> u64 {
    Rfc3339::parse("2026-12-01T00:00:00Z").expect("a time").unix() as u64
}

fn waiting() -> ActionAnswer {
    ActionAnswer::NeedsConfirmation {
        kind: ActionKind::AuthenticationRequired,
        since: Rfc3339::parse("2026-12-01T06:00:00Z").expect("a time"),
        url: PageUrl::new(PAGE),
    }
}

fn plan(action: Option<ActionAnswer>) -> RenewalSeen {
    RenewalSeen {
        plan: Some(String::from("ck_1")),
        action,
        ..RenewalSeen::default()
    }
}

#[test]
fn the_banner_follows_the_unpaid_clock_of_the_contract() {
    let _words = crate::l10n::in_english();
    let at = until();
    let day = |key: &str, now: u64| {
        let phrase = confirm_phrase("Photos", Some(at), now);
        assert_eq!(phrase.key, key, "{now}");
        assert_eq!(phrase.get("drive"), Some(&Arg::from("Photos")));
        phrase
    };
    // still inside the paid period: the plain notice, no dates
    let notice = day("azdrive-confirm-notice", at - 5 * DAY);
    assert_eq!(notice.get("readonly"), None);
    // the month is unpaid: read-only 14 days after the period ends, locked on day 104
    let warning = day("azdrive-confirm-warning", at + 3 * DAY);
    assert_eq!(warning.get("readonly"), Some(&Arg::from("2026-12-15")));
    assert_eq!(warning.get("locked"), Some(&Arg::from("2027-03-15")));
    // read-only: only the lock is ahead
    let alarm = day("azdrive-confirm-alarm", at + 54 * DAY);
    assert_eq!(alarm.get("readonly"), None);
    assert_eq!(alarm.get("locked"), Some(&Arg::from("2027-03-15")));
    // the instants belong to the later state
    day("azdrive-confirm-warning", at);
    day("azdrive-confirm-alarm", at + 14 * DAY);
    day("azdrive-confirm-locked", at + 104 * DAY);
    day("azdrive-confirm-locked", at + 400 * DAY);
    // a period the window does not know yet is the plain notice
    assert_eq!(confirm_phrase("Photos", None, at).key, "azdrive-confirm-notice");
    // the edge of time does not overflow
    assert_eq!(confirm_phrase("Photos", Some(u64::MAX), 0).key, "azdrive-confirm-notice");
    assert_eq!(confirm_phrase("Photos", Some(0), u64::MAX).key, "azdrive-confirm-locked");
}

#[test]
fn every_banner_reads_in_english_and_german_with_its_drive_and_no_placeholder_left() {
    let _words = keep(&sources());
    let at = until();
    let cases = [
        (at - 5 * DAY, "azdrive-confirm-notice"),
        (at + 3 * DAY, "azdrive-confirm-warning"),
        (at + 54 * DAY, "azdrive-confirm-alarm"),
        (at + 104 * DAY, "azdrive-confirm-locked"),
    ];
    for locale in ["en-US", "de-DE"] {
        let _language = set_locale(locale);
        for (now, key) in cases {
            let phrase = confirm_phrase("Photos", Some(at), now);
            assert_eq!(phrase.key, key);
            let text = t_phrase(&phrase);
            assert!(text.contains("Photos"), "{locale} {key}: {text}");
            assert!(!text.contains('{') && !text.contains('$'), "{locale} {key}: {text}");
            assert!(!text.contains(key), "{locale} {key}: the key itself was shown: {text}");
        }
    }
    let _language = set_locale("de-DE");
    let warning = t_phrase(&confirm_phrase("Photos", Some(at), at + 3 * DAY));
    assert!(warning.contains("2026-12-15") && warning.contains("2027-03-15"), "{warning}");
    let _language = set_locale("en-US");
}

#[test]
fn the_asking_has_a_pace_and_only_a_plan_is_asked() {
    let now = 1_000_000;
    // no plan: nothing to ask
    assert!(!ask_due(&RenewalSeen::default(), now));
    // never asked: at once
    assert!(ask_due(&plan(None), now));
    // while nothing waits: not more than every ten minutes
    let mut idle = plan(Some(ActionAnswer::Nothing));
    idle.asked_at = Some(now - ASK_IDLE_SECS + 1);
    assert!(!ask_due(&idle, now));
    idle.asked_at = Some(now - ASK_IDLE_SECS);
    assert!(ask_due(&idle, now));
    // while it waits: the payer is coming back, so every half minute
    let mut waits = plan(Some(waiting()));
    waits.asked_at = Some(now - ASK_WAITING_SECS + 1);
    assert!(!ask_due(&waits, now));
    waits.asked_at = Some(now - ASK_WAITING_SECS);
    assert!(ask_due(&waits, now));
    const { assert!(ASK_WAITING_SECS < ASK_IDLE_SECS) };
    // a clock that went backwards asks again at once instead of waiting for the future
    waits.asked_at = Some(now + 10 * DAY);
    assert!(ask_due(&waits, now));
}

#[test]
fn a_look_without_an_answer_keeps_what_the_window_knew_for_the_same_plan() {
    let known = plan(Some(waiting()));
    // no answer: the banner stays
    let kept = keep_known_action(Some(&known), plan(None));
    assert_eq!(kept.action, known.action);
    // an answer replaces it
    let gone = keep_known_action(Some(&known), plan(Some(ActionAnswer::Nothing)));
    assert_eq!(gone.action, Some(ActionAnswer::Nothing));
    // another plan, or none: nothing is carried over
    let mut other = plan(None);
    other.plan = Some(String::from("ck_2"));
    assert_eq!(keep_known_action(Some(&known), other).action, None);
    let no_plan = RenewalSeen::default();
    assert_eq!(keep_known_action(Some(&known), no_plan).action, None);
    assert_eq!(keep_known_action(None, plan(None)).action, None);
}

#[test]
fn what_is_said_once_is_the_bank_asking_and_the_payment_confirmed_not_a_plan_that_ended() {
    let asked = waiting();
    assert_eq!(action_move(None, Some(&asked)), ActionMove::Asked);
    assert_eq!(action_move(Some(&ActionAnswer::Nothing), Some(&asked)), ActionMove::Asked);
    assert_eq!(action_move(Some(&asked), Some(&asked)), ActionMove::Same, "said once");
    assert_eq!(action_move(Some(&asked), Some(&ActionAnswer::Nothing)), ActionMove::Confirmed);
    assert_eq!(action_move(Some(&asked), Some(&ActionAnswer::PlanEnded)), ActionMove::Same);
    assert_eq!(action_move(Some(&asked), Some(&ActionAnswer::Unknown)), ActionMove::Same);
    assert_eq!(action_move(Some(&asked), None), ActionMove::Same, "no answer says nothing");
    assert_eq!(action_move(None, Some(&ActionAnswer::Nothing)), ActionMove::Same);
}

#[test]
fn the_button_opens_the_providers_page_and_only_while_something_waits() {
    let waits = plan(Some(waiting()));
    assert_eq!(page_to_open(Some(&waits)), Some(PAGE));
    assert_eq!(page_to_open(Some(&plan(Some(ActionAnswer::Nothing)))), None);
    assert_eq!(page_to_open(Some(&plan(Some(ActionAnswer::PlanEnded)))), None);
    assert_eq!(page_to_open(Some(&plan(None))), None);
    assert_eq!(page_to_open(None), None);
}

#[test]
fn only_a_web_address_goes_to_the_opener() {
    for ok in [
        PAGE,
        "http://127.0.0.1:8784/stripe/i/in_1",
        "http://localhost/stripe/i/in_1",
        "http://[::1]:8784/i",
    ] {
        assert!(page_is_openable(ok), "{ok}");
    }
    let too_long = format!("https://invoice.stripe.com/i/{}", "a".repeat(2100));
    for bad in [
        "",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "http://invoice.stripe.com/i/in_1",
        "http://localhost.evil.example/i",
        "http://127.0.0.1.evil.example/i",
        "https://invoice.stripe.com/i/with space",
        "https://invoice.stripe.com/i/line\nbreak",
        too_long.as_str(),
    ] {
        assert!(!page_is_openable(bad), "{bad:?}");
    }
    let shown = plan(Some(ActionAnswer::NeedsConfirmation {
        kind: ActionKind::AuthenticationRequired,
        since: Rfc3339::parse("2026-12-01T06:00:00Z").expect("a time"),
        url: PageUrl::new("javascript:alert(1)"),
    }));
    assert_eq!(page_to_open(Some(&shown)), None, "the button opens nothing it should not");
}

#[test]
fn the_page_link_is_a_secret_of_the_payer_and_the_window_data_never_shows_it() {
    let seen = plan(Some(waiting()));
    let shown = format!("{seen:?}");
    assert!(!shown.contains("secretsecret") && !shown.contains("stripe.com"), "{shown}");
    // nor does any of the words the window says
    let _words = keep(&sources());
    for locale in ["en-US", "de-DE"] {
        let _language = set_locale(locale);
        for now in [until() - DAY, until() + DAY, until() + 60 * DAY, until() + 200 * DAY] {
            let text = t_phrase(&confirm_phrase("Photos", Some(until()), now));
            assert!(!text.contains("http") && !text.contains("stripe"), "{text}");
        }
    }
    let _language = set_locale("en-US");
}
