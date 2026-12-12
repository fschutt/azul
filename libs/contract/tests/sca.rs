//! The strong-customer-authentication words of the contract: the one 3-D Secure request value, the
//! answer of a plan's action question and its refusals, and the unpaid clock the banner reads.
//! The expected JSON is written out here, not in a golden fixture: adding a fixture moves the
//! digest the services pin, and these types add nothing a service reads before it is built
//! against this revision.

use azlin_contract::{
    banner, standing, unpaid_promise, ActionAnswer, ActionKind, ActionRefusal, PageUrl, Rfc3339,
    Standing, Urgency, CARD_3DS_FIELD, CARD_3DS_REQUEST, CARD_3DS_VALUES, LOCK_AFTER_SECS,
    READ_ONLY_SECS, WRITABLE_GRACE_SECS,
};
use serde_json::json;

const DAY: i64 = 86_400;
/// 2026-12-09 12:00 UTC.
const T: i64 = 1_796_817_600;

#[test]
fn sca_the_card_request_is_one_value_stripe_documents_and_asks_for_a_challenge() {
    assert!(CARD_3DS_VALUES.contains(&CARD_3DS_REQUEST));
    assert_eq!(CARD_3DS_VALUES, ["automatic", "any", "challenge"]);
    // the owner wants a real second factor on every card payment the issuer supports: never the
    // provider's own judgement ("automatic")
    assert_ne!(CARD_3DS_REQUEST, "automatic");
    assert_eq!(CARD_3DS_REQUEST, "challenge");
    assert_eq!(CARD_3DS_FIELD, "payment_method_options[card][request_three_d_secure]");
}

#[test]
fn sca_a_waiting_confirmation_reads_and_writes_the_wire_shape() {
    let answer = ActionAnswer::NeedsConfirmation {
        kind: ActionKind::AuthenticationRequired,
        since: Rfc3339::from_unix(T - T.rem_euclid(DAY)),
        url: PageUrl::new("https://invoice.stripe.com/i/acct_x/test_y"),
    };
    let wire = serde_json::to_value(&answer).expect("writes");
    assert_eq!(
        wire,
        json!({
            "status": "needs_confirmation",
            "kind": "authentication_required",
            "since": "2026-12-09T00:00:00Z",
            "url": "https://invoice.stripe.com/i/acct_x/test_y",
        })
    );
    let back: ActionAnswer = serde_json::from_value(wire).expect("reads");
    assert_eq!(back, answer);
    assert!(back.needs_payer());
}

#[test]
fn sca_nothing_waiting_and_an_ended_plan_carry_no_page() {
    let none: ActionAnswer = serde_json::from_value(json!({"status": "none"})).expect("reads");
    assert_eq!(none, ActionAnswer::Nothing);
    assert!(!none.needs_payer());
    let ended: ActionAnswer = serde_json::from_value(json!({"status": "plan_ended"})).expect("reads");
    assert_eq!(ended, ActionAnswer::PlanEnded);
    assert!(!ended.needs_payer());
    assert_eq!(serde_json::to_value(&none).expect("writes"), json!({"status": "none"}));
}

#[test]
fn sca_a_newer_servers_words_are_read_as_unknown_never_as_a_success() {
    let newer: ActionAnswer = serde_json::from_value(json!({"status": "wait_for_bank"})).expect("reads");
    assert_eq!(newer, ActionAnswer::Unknown);
    assert!(!newer.needs_payer());
    let kind: ActionKind = serde_json::from_value(json!("biometric_required")).expect("reads");
    assert_eq!(kind, ActionKind::Unknown);
    let refusal: ActionRefusal = serde_json::from_value(json!({"error": "other"})).expect("reads");
    assert_eq!(refusal, ActionRefusal::Unknown);
}

#[test]
fn sca_the_page_link_is_a_secret_and_debug_never_shows_it() {
    let url = PageUrl::new("https://invoice.stripe.com/i/acct_x/test_secretsecretsecret");
    let shown = format!("{url:?}");
    assert!(!shown.contains("secretsecret"), "{shown}");
    assert!(!shown.contains("stripe.com"), "{shown}");
    let answer = ActionAnswer::NeedsConfirmation {
        kind: ActionKind::AuthenticationRequired,
        since: Rfc3339::from_unix(T),
        url,
    };
    let shown = format!("{answer:?}");
    assert!(!shown.contains("secretsecret"), "{shown}");
    assert_eq!(
        match &answer {
            ActionAnswer::NeedsConfirmation { url, .. } => url.expose(),
            _ => "",
        },
        "https://invoice.stripe.com/i/acct_x/test_secretsecretsecret"
    );
}

#[test]
fn sca_every_refusal_has_its_word_its_status_and_parses_back() {
    let table = [
        (ActionRefusal::IssueKeyRequired, "issue_key_required", 400),
        (ActionRefusal::IssueKeyWrong, "issue_key_wrong", 403),
        (ActionRefusal::NoSuchCheckout, "no_such_checkout", 404),
        (ActionRefusal::NotRecurring, "not_recurring", 409),
        (ActionRefusal::ProviderUnavailable, "provider_unavailable", 502),
    ];
    for (refusal, word, status) in table {
        assert_eq!(refusal.as_str(), word);
        assert_eq!(refusal.status(), status);
        assert_eq!(ActionRefusal::parse(word), Some(refusal));
        assert_eq!(
            serde_json::to_value(refusal).expect("writes"),
            json!({"error": word})
        );
    }
    assert_eq!(ActionRefusal::parse("unknown"), None);
    assert_eq!(ActionRefusal::parse("nonsense"), None);
    assert!(ActionRefusal::ProviderUnavailable.is_transient());
    assert!(!ActionRefusal::IssueKeyWrong.is_transient());
    assert_eq!(ActionRefusal::ALL.len(), table.len() + 1);
}

#[test]
fn sca_the_unpaid_clock_is_the_contracts_and_day_104_is_the_lock() {
    assert_eq!(WRITABLE_GRACE_SECS, 14 * DAY);
    assert_eq!(READ_ONLY_SECS, 90 * DAY);
    assert_eq!(LOCK_AFTER_SECS, 104 * DAY);
    assert!(unpaid_promise().contains("104"), "{}", unpaid_promise());
    let until = T;
    assert_eq!(standing(until, until - 1), Standing::Running { until });
    // the instants belong to the later state
    assert_eq!(
        standing(until, until),
        Standing::Writable {
            read_only_at: until + 14 * DAY,
            locked_at: until + 104 * DAY
        }
    );
    assert!(matches!(standing(until, until + 14 * DAY - 1), Standing::Writable { .. }));
    assert_eq!(
        standing(until, until + 14 * DAY),
        Standing::ReadOnly {
            locked_at: until + 104 * DAY
        }
    );
    assert!(matches!(standing(until, until + 104 * DAY - 1), Standing::ReadOnly { .. }));
    assert_eq!(
        standing(until, until + 104 * DAY),
        Standing::Locked {
            since: until + 104 * DAY
        }
    );
}

#[test]
fn sca_a_waiting_confirmation_does_not_stretch_the_clock() {
    let until = T;
    // five days before the period ends: a notice, 19 days to read-only, 109 to the lock
    let b = banner(Some(until), until - 5 * DAY);
    assert_eq!(b.urgency, Urgency::Notice);
    assert_eq!(b.days_to_read_only, Some(19));
    assert_eq!(b.days_to_lock, Some(109));
    // three days into the grace: a warning, 11 days to read-only
    let b = banner(Some(until), until + 3 * DAY);
    assert_eq!(b.urgency, Urgency::Warning);
    assert_eq!(b.days_to_read_only, Some(11));
    assert_eq!(b.days_to_lock, Some(101));
    // read-only for 40 days: an alarm, 50 days to the lock, no read-only date ahead
    let b = banner(Some(until), until + 54 * DAY);
    assert_eq!(b.urgency, Urgency::Alarm);
    assert_eq!(b.days_to_read_only, None);
    assert_eq!(b.days_to_lock, Some(50));
    // the last day: still read-only, 1 day left (a started day counts)
    let b = banner(Some(until), until + 104 * DAY - 3_600);
    assert_eq!(b.urgency, Urgency::Alarm);
    assert_eq!(b.days_to_lock, Some(1));
    // locked: nothing is ahead
    let b = banner(Some(until), until + 105 * DAY);
    assert_eq!(b.urgency, Urgency::Locked);
    assert_eq!((b.days_to_read_only, b.days_to_lock), (None, None));
}

#[test]
fn sca_a_period_the_app_does_not_know_yet_is_the_plain_notice() {
    let b = banner(None, T);
    assert_eq!(b.urgency, Urgency::Notice);
    assert_eq!((b.days_to_read_only, b.days_to_lock), (None, None));
}

#[test]
fn sca_a_period_at_the_edge_of_time_does_not_overflow() {
    assert!(matches!(standing(i64::MAX, 0), Standing::Running { .. }));
    assert!(matches!(standing(i64::MIN, 0), Standing::Locked { .. }));
    let b = banner(Some(i64::MAX), 0);
    assert_eq!(b.urgency, Urgency::Notice);
}
