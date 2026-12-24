//! What a rule asks, how long, since when: read as a person reads it, in both languages.

use azworkspace_core::metrics::{
    condition::Scope,
    model::CATALOG,
    num::Num,
    own_rules::{draft, metrics_of},
    rules::{default_rules, shipped},
    Kind, Limits,
};

use super::*;

fn in_german() -> azul_appkit::l10n::FluentWordsGuard {
    azul_appkit::l10n::keep_in(&crate::l10n::sources(), "de")
}

fn said(id: &str) -> String {
    sentence(&shipped(id).expect("a shipped rule"))
}

fn asks(metric: &str, when: Condition, for_seconds: u64) -> String {
    let mut rule = draft(metric, "x").expect("a rule for a metric of the catalog");
    rule.when = when;
    rule.for_seconds = for_seconds;
    sentence(&rule)
}

#[test]
fn the_shipped_rules_read_as_sentences_in_german() {
    let _words = in_german();
    assert_eq!(said("disk-85"), "Platte über 85 %, 10 Minuten lang");
    assert_eq!(said("server-down"), "Server antwortet nicht, 5 Minuten lang");
    assert_eq!(said("reboot-needed"), "Neustart nötig, 1 Tag lang");
    assert_eq!(said("cert-14"), "Zertifikat läuft in weniger als 14 Tagen ab");
    assert_eq!(said("queue-growing"), "Mail-Warteschlange: in 30 Minuten um mehr als 10 gestiegen, 10 Minuten lang");
    assert_eq!(said("port-closed-app"), "Mail-Port geschlossen, von diesem Gerät aus, 15 Minuten lang");
    assert_eq!(said("sync-lag-1d"), "Rückstand der Mail-Sicherung über 1 Tag, 10 Minuten lang");
    assert_eq!(said("storage-waiting"), "Server wartet auf den Speicher, 10 Minuten lang");
    assert_eq!(said("storage-down"), "Server erreicht den Speicher nicht, 10 Minuten lang");
    assert_eq!(said("failed-files"), "Nicht im Speicher gesicherte Dateien: mindestens 1, 30 Minuten lang");
}

#[test]
fn the_shipped_rules_read_as_sentences_in_english() {
    let _words = crate::l10n::in_english();
    assert_eq!(said("disk-85"), "Disk over 85 %, for 10 minutes");
    assert_eq!(said("server-down"), "Server does not answer, for 5 minutes");
    assert_eq!(said("reboot-needed"), "Restart needed, for 1 day");
    assert_eq!(said("cert-14"), "Certificate expires in less than 14 days");
    assert_eq!(said("queue-growing"), "Mail queue: up by more than 10 within 30 minutes, for 10 minutes");
}

#[test]
fn one_is_one_and_the_unit_is_the_greatest_that_says_it_whole() {
    let _words = in_german();
    assert_eq!([60, 90, 5400, 3600, 7200, 86_400, 172_800].map(how_long), ["1 Minute", "90 Sekunden", "90 Minuten", "1 Stunde", "2 Stunden", "1 Tag", "2 Tage"]);
    assert_eq!([20, 60, 7300, 86_400, 3 * 86_400].map(since), ["gerade eben", "seit 1 Minute", "seit 2 Stunden", "seit 24 Stunden", "seit 3 Tagen"]);
    assert_eq!(asks("domain.expiry.days", Condition::Under(Num::of(1.0)), 0), "Domain läuft in weniger als 1 Tag ab");
}

#[test]
fn a_number_has_its_unit_and_the_comma_of_the_language() {
    let _words = in_german();
    assert_eq!(amount(Unit::Percent, 88.0), "88 %");
    assert_eq!(amount(Unit::Days, 12.4), "12 Tagen");
    assert_eq!(amount(Unit::Days, 0.4), "weniger als einem Tag");
    assert_eq!(amount(Unit::Seconds, 7200.0), "2 Stunden");
    assert!(asks("server.load.1m", Condition::Over(Num::of(1.5)), 0).ends_with("über 1,5"));
}

/// No sentence of any rule that can be made shows a key, a sign of a formula, or a gap.
#[test]
fn every_rule_that_can_be_made_is_a_sentence() {
    for guard in [crate::l10n::in_english as fn() -> _, in_german] {
        let _words = guard();
        let of_all: Vec<Rule> = CATALOG.iter().filter_map(|info| draft(info.name, "x")).chain(default_rules()).collect();
        assert!(of_all.len() > CATALOG.len(), "every metric has a first rule");
        for rule in of_all {
            let whens: Vec<Condition> = match CATALOG.iter().find(|info| info.name == rule.metric).expect("a metric").kind {
                Kind::State => faults_of(&rule.metric).iter().copied().map(Condition::Fault).collect(),
                Kind::Counter => vec![rule.when],
                _ => vec![Condition::Over(Num::of(2.0)), Condition::Under(Num::of(2.0)), Condition::Rises { by: Num::of(2.0), within: 600 }],
            };
            for when in whens {
                let text = sentence(&Rule { when, for_seconds: 60, ..rule.clone() });
                assert!(!text.contains("azworkspace-") && !text.contains(['{', '}', '≥', '≤', '>', '<', '$']) && !text.contains("  "), "{}: {text}", rule.metric);
            }
        }
    }
}

#[test]
fn a_day_of_the_metrics_that_can_be_chosen_belongs_to_what_it_is_about() {
    for subject in [Subject::Server, Subject::Mail, Subject::Domain, Subject::Website, Subject::Runner] {
        for metric in metrics_of(subject) {
            assert_eq!(Subject::of(metric), subject, "{metric}");
        }
    }
}

#[test]
fn a_moment_of_today_is_its_clock_and_another_day_has_its_date() {
    let _words = in_german();
    let now = crate::ws_monitor::now();
    assert_eq!(moment(now, now).len(), 5, "{}", moment(now, now));
    let other = moment(now - 3 * 86_400, now);
    assert!(other.contains(", ") && other.len() > 7, "{other}");
    assert_eq!(until(End::Mended, now), "bis behoben");
    assert_eq!(until(End::At(now), now), format!("bis {}", moment(now, now)));
}

#[test]
fn a_place_is_the_name_of_the_server_and_then_the_rest() {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::sample(), azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None);
    let id = ws.workspace.servers[0].id.clone();
    ws.workspace.servers[0].name = "Mailserver".to_string();
    let key = |name: &str, labels: &[(&str, &str)]| Key::new(name, labels, &Limits::default()).expect("a key");
    assert_eq!(place_of(&ws, &key("server.disk.used.pct", &[("server", &id), ("mount", "/data")])), "Mailserver, /data");
    assert_eq!(place_of(&ws, &key("mail.port.closed", &[("server", &id), ("port", "25"), ("from", "app")])), "Mailserver, 25");
    assert_eq!(place_of(&ws, &key("mail.dns.drift", &[("domain", "example.org"), ("check", "spf")])), "example.org, spf");
}

/// Somebody's own rule says its name, where it is and the number; and what has expired does not expire "in less than a day".
#[test]
fn the_line_of_an_own_rule_and_of_something_expired() {
    let _words = in_german();
    let key = |name: &str, labels: &[(&str, &str)]| Key::new(name, labels, &Limits::default()).expect("a key");
    let plain = Speech { name_of: &|_, _| None, amount: &amount };
    let line = |rule: &Rule, key: &Key, value: f64| crate::ws_look::say(&words_of(rule, key, value, plain));
    let mut own = draft("server.disk.used.pct", "Archiv voll").expect("a rule");
    own.scope = Scope::All;
    assert_eq!(line(&own, &key("server.disk.used.pct", &[("server", "srv-1"), ("mount", "/data")]), 91.0), "Archiv voll: srv-1, /data, 91 %");
    let state = draft("pages.down", "Shop weg").expect("a rule");
    assert_eq!(line(&state, &key("pages.down", &[("page", "shop.example.org")]), 1.0), "Shop weg: shop.example.org");
    let cert = shipped("cert-3").expect("a shipped rule");
    let of_server = key("mail.cert.days", &[("server", "mail.example.org")]);
    assert_eq!(line(&cert, &of_server, 0.5), "Das Zertifikat von mail.example.org läuft in weniger als einem Tag ab.");
    assert_eq!(line(&cert, &of_server, -2.0), "Das Zertifikat von mail.example.org ist abgelaufen.");
    let domain = shipped("domain-expiry-7").expect("a shipped rule");
    assert_eq!(line(&domain, &key("domain.expiry.days", &[("domain", "example.org")]), -1.0), "Die Domain example.org ist abgelaufen.");
}

#[test]
fn a_typed_number_is_read_as_the_language_writes_it() {
    {
        let _words = in_german();
        for (text, value) in [("85", 85.0), ("1,5", 1.5), ("1.5", 1.5), ("1.000", 1000.0), ("1.000,5", 1000.5), (" 100000 ", 100_000.0), ("100000,5", 100_000.5)] {
            assert_eq!(number_of(text), Some(value), "{text}");
        }
    }
    let _words = crate::l10n::in_english();
    for (text, value) in [("85", 85.0), ("1.5", 1.5), ("1,5", 1.5), ("1,000", 1000.0), ("1,000.5", 1000.5)] {
        assert_eq!(number_of(text), Some(value), "{text}");
    }
    for text in ["", ".", "much", "1.5.5", "85 %"] {
        assert_eq!(number_of(text), None, "{text}");
    }
}
