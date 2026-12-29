//! The alert state machine: for how long, clearing, flapping, silences and their end, stale series, and one line for each cause.

use azlin_metrics::{Filter, Key, Kind, Store};

use super::{
    alerts::*,
    condition::{faults_of, Condition, Fault, Scope, Subject},
    num::Num,
    rules::{default_rules, DEFAULTS},
    testkit::{fill, key, NOW},
};
use crate::{
    checks::{Fix, Level},
    words::Words,
};

const HOUR: u64 = 3600;

fn over(limit: f64) -> Condition {
    Condition::Over(Num::of(limit))
}

fn rule(id: &str, metric: &str, when: Condition, for_seconds: u64, severity: Severity) -> Rule {
    Rule {
        id: id.to_string(),
        name: None,
        metric: metric.to_string(),
        filters: Vec::new(),
        when,
        for_seconds,
        scope: Scope::All,
        severity,
        tell: Tell::Device,
        fix: None,
        group: None,
        enabled: true,
    }
}

fn disk_rule() -> Rule {
    rule("disk", "server.disk.used.pct", over(85.0), 0, Severity::Warning)
}

fn disk(server: &str) -> Key {
    key("server.disk.used.pct", &[("server", server), ("mount", "/")])
}

fn down(server: &str) -> Key {
    key("server.reach.down", &[("server", server)])
}

/// One point at minute `m` (from NOW) with value `v`.
fn at(store: &mut Store, k: &Key, m: u64, v: f64) {
    store.push(k, Kind::Gauge, NOW + m * 60, v).unwrap();
}

fn step(store: &Store, rules: &[Rule], state: &AlertState, minute: u64) -> (AlertState, Vec<Event>) {
    evaluate(store, rules, &Places::default(), state, NOW + minute * 60)
}

fn lines(state: &AlertState, rules: &[Rule], now: u64) -> Vec<Incident> {
    incidents(state, rules, &Places::default(), now, Speech::PLAIN)
}

/// Lays a silence over the first line, as the page does.
fn hush(state: &mut AlertState, rules: &[Rule], end: End, now: u64) {
    let line = lines(state, rules, now).remove(0);
    silence(state, About::Alert(line.first.id()), line.covers, end, now).unwrap();
}

fn whats(state: &AlertState) -> Vec<What> {
    state.log.iter().map(|change| change.what).collect()
}

#[test]
fn a_condition_has_to_hold_for_the_whole_time_before_the_alert_fires() {
    let rules = vec![Rule { for_seconds: 600, ..disk_rule() }];
    let k = disk("a");
    let mut store = Store::standard();
    let mut state = AlertState::default();
    for m in 0..20 {
        at(&mut store, &k, m, if m >= 5 { 90.0 } else { 50.0 });
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        if m < 15 {
            assert!(events.is_empty(), "minute {m}");
        }
        if m == 15 {
            assert_eq!(events.len(), 1, "it has held for ten minutes since minute 5");
            assert_eq!((events[0].kind, events[0].level, events[0].notify), (EventKind::Fired, Level::Warn, true));
        }
        if m > 15 {
            assert!(events.is_empty(), "no second event while it keeps firing");
        }
    }
    assert_eq!(state.active.len(), 1);
    assert_eq!(state.active[0].phase, Phase::Firing);
    assert_eq!(whats(&state), [What::Fired]);
}

#[test]
fn a_dip_before_the_time_is_up_starts_the_count_again() {
    let rules = vec![Rule { for_seconds: 600, ..disk_rule() }];
    let k = disk("a");
    let mut store = Store::standard();
    let mut state = AlertState::default();
    for m in 0..30u64 {
        at(&mut store, &k, m, if m == 8 { 50.0 } else { 90.0 });
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        if m <= 18 {
            assert!(events.is_empty(), "minute {m}");
        }
        if m == 19 {
            assert_eq!(events.len(), 1, "ten minutes after the first point past the dip, at minute 9");
        }
    }
}

#[test]
fn an_alert_clears_only_after_the_clear_time_and_a_wobble_does_not_flicker() {
    let rules = vec![disk_rule()];
    let k = disk("a");
    let mut store = Store::standard();
    let mut state = AlertState::default();
    let mut all: Vec<(u64, Event)> = Vec::new();
    // high for 10 minutes, a 3 minute dip, high again, then low for good
    for m in 0..40u64 {
        at(&mut store, &k, m, if (10..13).contains(&m) || m >= 25 { 50.0 } else { 90.0 });
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        all.extend(events.into_iter().map(|e| (m, e)));
    }
    let kinds: Vec<(u64, EventKind)> = all.iter().map(|(m, e)| (*m, e.kind)).collect();
    // fired at 0 once, the dip of 3 minutes did not clear it, it cleared 5 minutes after minute 25
    assert_eq!(kinds, vec![(0, EventKind::Fired), (30, EventKind::Resolved)]);
    assert!(state.active.is_empty());
    assert_eq!(whats(&state), [What::Fired, What::Resolved]);
}

#[test]
fn an_alert_that_fires_again_inside_the_flap_window_does_not_notify_again() {
    let rules = vec![disk_rule()];
    let k = disk("a");
    let mut store = Store::standard();
    let mut state = AlertState::default();
    let mut fired: Vec<(u64, bool)> = Vec::new();
    // high, low for 10 minutes (cleared), high again 5 minutes later: inside half an hour
    for m in 0..40u64 {
        at(&mut store, &k, m, if (5..15).contains(&m) { 50.0 } else { 90.0 });
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        fired.extend(events.iter().filter(|e| e.kind == EventKind::Fired).map(|e| (m, e.notify)));
    }
    assert_eq!(fired, vec![(0, true), (15, false)], "two fires, one notification");
    // the history still has both
    assert_eq!(state.log.iter().filter(|c| c.what == What::Fired).count(), 2);
}

#[test]
fn the_flap_guard_lets_a_later_alert_notify_again() {
    let rules = vec![disk_rule()];
    let k = disk("a");
    let mut store = Store::standard();
    let mut state = AlertState::default();
    let mut notified = 0;
    for m in 0..120u64 {
        at(&mut store, &k, m, if (5..60).contains(&m) { 50.0 } else { 90.0 });
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        notified += events.iter().filter(|e| e.kind == EventKind::Fired && e.notify).count();
    }
    assert_eq!(notified, 2, "the second fire is an hour after the first");
}

/// The way of one alert that the owner asked for: it fires, is silenced for an hour, comes back and tells again, is mended, and all of it is
/// in the history.
#[test]
fn an_alert_that_is_silenced_for_an_hour_comes_back_and_is_told_again() {
    let rules = vec![disk_rule()];
    let k = disk("a");
    let mut store = Store::standard();
    at(&mut store, &k, 0, 90.0);
    let (mut state, events) = step(&store, &rules, &AlertState::default(), 0);
    assert!(events[0].notify);
    hush(&mut state, &rules, End::At(NOW + HOUR), NOW);
    let mut told = Vec::new();
    for m in 1..80u64 {
        at(&mut store, &k, m, if m < 70 { 90.0 } else { 40.0 });
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        let shown = lines(&state, &rules, NOW + m * 60).len();
        assert_eq!(shown, usize::from((60..75).contains(&m)), "minute {m}");
        told.extend(events.into_iter().filter(|e| e.notify).map(|e| (m, e.kind)));
    }
    assert_eq!(told, [(60, EventKind::Returned), (75, EventKind::Resolved)]);
    assert!(state.quiet.is_empty(), "a silence that is over is gone");
    assert_eq!(whats(&state), [What::Fired, What::Silenced(End::At(NOW + HOUR)), What::Returned, What::Resolved]);
}

#[test]
fn a_silence_until_it_is_mended_ends_with_the_alert_and_the_next_one_is_told() {
    let rules = vec![disk_rule()];
    let k = disk("a");
    let mut store = Store::standard();
    at(&mut store, &k, 0, 90.0);
    let (mut state, _) = step(&store, &rules, &AlertState::default(), 0);
    hush(&mut state, &rules, End::Mended, NOW);
    let mut told = Vec::new();
    // wrong for two hours, fine for one, wrong again
    for m in 1..200u64 {
        at(&mut store, &k, m, if (120..180).contains(&m) { 40.0 } else { 90.0 });
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        told.extend(events.into_iter().filter(|e| e.notify).map(|e| (m, e.kind)));
        assert_eq!(state.quiet.len(), usize::from(m < 125), "minute {m}");
    }
    assert_eq!(told, [(180, EventKind::Fired)]);
}

#[test]
fn a_silence_hides_what_it_was_laid_over_and_lets_a_worse_thing_through() {
    let rules: Vec<Rule> = default_rules().into_iter().filter(|r| r.group.as_deref() == Some("disk")).collect();
    let (a, b) = (disk("a"), disk("b"));
    let mut store = Store::standard();
    fill(&mut store, &a, Kind::Gauge, NOW, 30, |_| 90.0);
    fill(&mut store, &b, Kind::Gauge, NOW, 30, |_| 50.0);
    let (mut state, _) = step(&store, &rules, &AlertState::default(), 0);
    hush(&mut state, &rules, End::Mended, NOW);
    assert!(lines(&state, &rules, NOW).is_empty());
    for m in 1..12 {
        at(&mut store, &a, m, 97.0);
        at(&mut store, &b, m, 90.0);
    }
    let (state, events) = step(&store, &rules, &state, 11);
    let told: Vec<(&str, &str)> = events.iter().filter(|e| e.notify).map(|e| (e.rule.as_str(), e.key.label("server").unwrap())).collect();
    assert_eq!(told, [("disk-85", "b"), ("disk-95", "a")], "another server, and the same disk almost full");
    assert_eq!(lines(&state, &rules, NOW + 660).len(), 2);
    // the other way round: silencing the worse one does not bring up the milder one
    let mut state = state;
    hush(&mut state, &rules, End::Mended, NOW + 660);
    assert!(lines(&state, &rules, NOW + 660).iter().all(|line| line.first.key == b));
}

#[test]
fn the_silences_are_capped_in_number_and_in_time_and_one_takes_the_place_of_another() {
    let mut state = AlertState::default();
    let id = |i: usize| AlertId { rule: format!("r{i}"), key: disk("a") };
    let about = |i: usize| About::Alert(id(i));
    let over = |i: usize| Covers::Alerts(vec![id(i)]);
    for i in 0..SILENCES_MAX {
        silence(&mut state, about(i), over(i), End::Mended, NOW).unwrap();
    }
    assert_eq!(silence(&mut state, about(99), over(99), End::Mended, NOW).unwrap_err().key, "azworkspace-monitor-limit-silences");
    silence(&mut state, about(0), over(0), End::At(u64::MAX), NOW).unwrap();
    assert_eq!(state.quiet.len(), SILENCES_MAX, "a new end for the same thing is no second silence");
    assert_eq!(state.quiet.last().unwrap().end, End::At(NOW + SILENCE_SECONDS.1));
    silence(&mut state, about(0), over(0), End::At(0), NOW).unwrap();
    assert_eq!(state.quiet.last().unwrap().end, End::At(NOW + SILENCE_SECONDS.0));
    for i in 0..SILENCES_MAX {
        unsilence(&mut state, &over(i), NOW);
    }
    assert!(state.quiet.is_empty());
    unsilence(&mut state, &over(5), NOW);
}

#[test]
fn who_ends_a_silence_sees_the_line_again_and_is_not_told() {
    let rules = vec![disk_rule()];
    let mut store = Store::standard();
    at(&mut store, &disk("a"), 0, 90.0);
    let (mut state, _) = step(&store, &rules, &AlertState::default(), 0);
    hush(&mut state, &rules, End::Mended, NOW);
    let covers = state.quiet[0].covers.clone();
    unsilence(&mut state, &covers, NOW + 60);
    assert_eq!(lines(&state, &rules, NOW + 60).len(), 1);
    assert_eq!(state.log.last().unwrap().what, What::Returned);
    let (_, events) = step(&store, &rules, &state, 1);
    assert!(events.is_empty());
}

/// A look finds things that no rule watches. They can be silenced too, and "until it is mended" ends when the look finds them no more.
#[test]
fn a_line_that_no_rule_watches_can_be_silenced() {
    let mut state = AlertState::default();
    let hush = |state: &mut AlertState, id: &str, end: End| {
        let about = About::Check { id: id.to_string(), source: "Mail server".to_string(), words: Words::new("azworkspace-check-disk-full") };
        silence(state, about, Covers::Check(id.to_string()), end, NOW).unwrap();
    };
    hush(&mut state, "server:a:disk", End::Mended);
    hush(&mut state, "server:a:tools", End::At(NOW + HOUR));
    assert!(is_check_silenced(&state, "server:a:disk", NOW + 9 * HOUR) && is_check_silenced(&state, "server:a:tools", NOW));
    assert!(!is_check_silenced(&state, "server:a:tools", NOW + HOUR) && !is_check_silenced(&state, "server:b:disk", NOW));
    let mut state = evaluate(&Store::standard(), &[], &Places::default(), &state, NOW + HOUR).0;
    assert_eq!(state.quiet.len(), 1, "the hour is over");
    mend_checks(&mut state, &|id| id == "server:a:disk");
    assert_eq!(state.quiet.len(), 1, "it is still there");
    mend_checks(&mut state, &|_| false);
    assert!(state.quiet.is_empty());
}

/// The server is off: its ports do not answer from here, its website is gone, and it was about to restart. That is one line and one
/// notification, and one silence for all of it.
#[test]
fn a_server_that_does_not_answer_takes_everything_on_it_into_one_line() {
    let rules = default_rules();
    let mut places = Places::default();
    places.put("page", "www.example.org", vec!["a".to_string()]);
    places.put("page", "shop.example.org", vec!["a".to_string(), "b".to_string()]);
    let mut store = Store::standard();
    let port = |port: &str| key("mail.port.closed", &[("server", "a"), ("port", port), ("from", "app")]);
    let page = |page: &str| key("pages.down", &[("page", page)]);
    for one in [port("25"), port("465"), port("587"), port("993"), page("www.example.org"), page("shop.example.org")] {
        fill(&mut store, &one, Kind::State, NOW, 30, |_| 1.0);
    }
    fill(&mut store, &down("a"), Kind::State, NOW, 30, |_| 2.0);
    let (mut state, events) = evaluate(&store, &rules, &places, &AlertState::default(), NOW);
    let told: Vec<&str> = events.iter().filter(|e| e.notify).map(|e| e.rule.as_str()).collect();
    assert_eq!(told, ["server-down", "pages-down"], "the shop is on a second server too, which answers");
    let shown = incidents(&state, &rules, &places, NOW, Speech::PLAIN);
    let server = shown.iter().find(|line| line.cause == Cause::ServerDown).unwrap();
    assert_eq!((shown.len(), server.first.rule.as_str(), server.more.len()), (2, "server-down", 5));
    assert_eq!(server.covers, Covers::Server("a".to_string()));
    let (about, covers) = (About::Alert(server.first.id()), server.covers.clone());
    silence(&mut state, about, covers, End::Mended, NOW).unwrap();
    let shown = incidents(&state, &rules, &places, NOW, Speech::PLAIN);
    assert_eq!(shown.iter().map(|line| line.first.key.label("page")).collect::<Vec<_>>(), [Some("shop.example.org")]);
    // the server is back, and a port stays closed: that is a thing of its own now
    for m in 1..=6u64 {
        store.push(&down("a"), Kind::State, NOW + m * 60, 0.0).unwrap();
        for one in [port("25"), port("465"), port("587"), port("993"), page("www.example.org"), page("shop.example.org")] {
            store.push(&one, Kind::State, NOW + m * 60, f64::from(u8::from(one == port("25")))).unwrap();
        }
        state = evaluate(&store, &rules, &places, &state, NOW + m * 60).0;
    }
    assert!(state.quiet.is_empty(), "the server answers, so the silence is over");
    let shown = incidents(&state, &rules, &places, NOW + 360, Speech::PLAIN);
    assert_eq!(shown.iter().map(|line| (line.cause, line.first.key.label("port"))).collect::<Vec<_>>(), [(Cause::Single, Some("25"))]);
}

#[test]
fn the_same_thing_several_times_in_one_place_is_one_line_and_one_notification() {
    let rules = default_rules();
    let mut store = Store::standard();
    let record = |domain: &str, check: &str| key("mail.dns.drift", &[("domain", domain), ("check", check)]);
    for (one, value) in [(record("example.org", "mx"), 2.0), (record("example.org", "spf"), 1.0), (record("example.org", "dkim"), 1.0), (record("example.net", "spf"), 1.0)] {
        fill(&mut store, &one, Kind::State, NOW, 30, |_| value);
    }
    let (state, events) = step(&store, &rules, &AlertState::default(), 0);
    assert_eq!(events.iter().filter(|e| e.notify).count(), 2, "one for each domain");
    let shown = lines(&state, &rules, NOW);
    let seen: Vec<_> = shown.iter().map(|line| (line.cause, line.first.key.label("domain").unwrap(), line.first.key.label("check").unwrap(), line.more.len())).collect();
    assert_eq!(seen, [(Cause::Alike, "example.org", "mx", 2), (Cause::Single, "example.net", "spf", 0)], "the worst is what the line is about");
}

#[test]
fn a_rule_that_tells_nobody_has_a_line_and_no_notification() {
    let rules = vec![Rule { tell: Tell::Nobody, ..disk_rule() }];
    let mut store = Store::standard();
    at(&mut store, &disk("a"), 0, 90.0);
    let (state, events) = step(&store, &rules, &AlertState::default(), 0);
    assert_eq!((events.len(), events[0].notify, lines(&state, &rules, NOW).len()), (1, false, 1));
}

#[test]
fn a_rule_for_some_servers_leaves_the_others_alone() {
    let rules = vec![Rule { scope: Scope::Only(vec!["b".to_string()]), ..disk_rule() }];
    let mut store = Store::standard();
    for server in ["a", "b"] {
        at(&mut store, &disk(server), 0, 90.0);
    }
    let (state, _) = step(&store, &rules, &AlertState::default(), 0);
    assert_eq!(state.active.iter().map(|a| a.key.label("server").unwrap()).collect::<Vec<_>>(), ["b"]);
}

#[test]
fn what_was_taken_out_takes_its_alerts_and_silences_with_it() {
    let rules = vec![disk_rule()];
    let mut store = Store::standard();
    for server in ["a", "b"] {
        at(&mut store, &disk(server), 0, 90.0);
    }
    let (mut state, _) = step(&store, &rules, &AlertState::default(), 0);
    hush(&mut state, &rules, End::Mended, NOW);
    let About::Alert(about) = &state.quiet[0].about else { panic!("it is about an alert") };
    let hushed = about.key.label("server").unwrap().to_string();
    forget(&mut state, "server", &hushed);
    assert!(state.quiet.is_empty() && state.active.len() == 1);
    assert_ne!(state.active[0].key.label("server"), Some(hushed.as_str()));
    assert_eq!(state.log.len(), 3, "the history keeps what it did");
}

#[test]
fn a_series_with_no_new_points_keeps_its_alert_and_does_not_clear_it() {
    let rules = vec![disk_rule()];
    let k = disk("a");
    let mut store = Store::standard();
    at(&mut store, &k, 0, 99.0);
    let (state, events) = step(&store, &rules, &AlertState::default(), 0);
    assert_eq!(events.len(), 1);
    // an hour later with no point: still firing, no event
    let (state, events) = step(&store, &rules, &state, 60);
    assert!(events.is_empty());
    assert_eq!(state.active.len(), 1);
    assert_eq!(state.active[0].phase, Phase::Firing);
}

#[test]
fn an_alert_of_a_rule_that_is_turned_off_is_dropped() {
    let mut rules = vec![disk_rule()];
    let mut store = Store::standard();
    at(&mut store, &disk("a"), 0, 99.0);
    let (state, _) = step(&store, &rules, &AlertState::default(), 0);
    assert_eq!(state.active.len(), 1);
    rules[0].enabled = false;
    let (state, events) = step(&store, &rules, &state, 1);
    assert!(state.active.is_empty() && events.is_empty());
}

#[test]
fn the_rule_filters_pick_the_series() {
    let mut r = rule("r", "mail.port.closed", Condition::Fault(Fault::Any), 0, Severity::Critical);
    r.filters = vec![Filter::Eq("from".to_string(), "server".to_string())];
    let mut store = Store::standard();
    for from in ["server", "app"] {
        let k = key("mail.port.closed", &[("server", "a"), ("port", "25"), ("from", from)]);
        store.push(&k, Kind::State, NOW, 1.0).unwrap();
    }
    let (state, events) = step(&store, &[r], &AlertState::default(), 0);
    assert_eq!(events.len(), 1);
    assert_eq!(state.active[0].key.label("from"), Some("server"));
}

#[test]
fn a_queue_that_rises_by_more_than_the_limit_over_the_window_fires() {
    let rules = vec![rule("queue", "mail.queue.length", Condition::Rises { by: Num::of(10.0), within: 1800 }, 0, Severity::Warning)];
    let k = key("mail.queue.length", &[("server", "a")]);
    let mut store = Store::standard();
    let mut first_fire = None;
    let mut state = AlertState::default();
    for m in 0..90u64 {
        // flat at 5 for an hour, then it grows by 1 a minute
        let v = if m < 60 { 5.0 } else { 5.0 + (m - 59) as f64 };
        at(&mut store, &k, m, v);
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        if first_fire.is_none() && events.iter().any(|e| e.kind == EventKind::Fired) {
            first_fire = Some(m);
        }
    }
    // it rose by more than 10 over 30 minutes when the value is 5 + 11 at minute 70
    assert_eq!(first_fire, Some(70));
    // a series that is shorter than the window cannot rise over it
    let mut short = Store::standard();
    at(&mut short, &k, 0, 500.0);
    let (_, events) = step(&short, &rules, &AlertState::default(), 0);
    assert!(events.is_empty());
}

#[test]
fn the_same_inputs_always_give_the_same_answer() {
    let rules = default_rules();
    let mut store = Store::standard();
    fill(&mut store, &disk("a"), Kind::Gauge, NOW, 30, |_| 97.0);
    fill(&mut store, &key("mail.cert.days", &[("server", "a")]), Kind::Gauge, NOW, 30, |_| 2.0);
    let one = step(&store, &rules, &AlertState::default(), 0);
    let two = step(&store, &rules, &AlertState::default(), 0);
    assert_eq!(one, two);
    // and what is saved and loaded gives the same next step
    let mut state = one.0;
    hush(&mut state, &rules, End::Mended, NOW);
    let saved: AlertState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
    assert_eq!(saved, state);
    assert_eq!(step(&store, &rules, &saved, 1).0, step(&store, &rules, &state, 1).0);
}

/// The alerts are one part of the file that has the servers, the domains and the people: what an older build wrote there must not cost those.
#[test]
fn what_an_older_build_kept_of_the_alerts_does_not_break_the_file() {
    let old = r#"{"active":[{"rule":"disk-85","key":{"name":"server.disk.used.pct","labels":[["server","srv-1"]]},"phase":"Firing","since":5,"fired_at":5,"acked":7,"notified":true,"value":88.0,"last_seen":9}],
        "silences":[{"rule":"disk-85","labels":[["server","srv-1"]],"from":5,"until":9}],
        "history":[{"t":5,"rule":"disk-85","labels":"server=srv-1","what":"Acked"}],"notified":[{"id":"x","at":5}]}"#;
    let state: AlertState = serde_json::from_str(old).unwrap();
    assert_eq!((state.active.len(), state.quiet.len(), state.log.len()), (1, 0, 0));
}

#[test]
fn of_the_rules_of_one_group_only_the_worst_has_a_line() {
    let rules = default_rules();
    let mut store = Store::standard();
    fill(&mut store, &disk("a"), Kind::Gauge, NOW, 30, |_| 97.0);
    let (state, events) = step(&store, &rules, &AlertState::default(), 0);
    assert_eq!(state.active.len(), 2, "both rules of the group hold");
    assert_eq!(events.iter().filter(|e| e.notify).map(|e| e.rule.as_str()).collect::<Vec<_>>(), ["disk-95"], "one of them is told");
    let shown = lines(&state, &rules, NOW);
    assert_eq!((shown.len(), shown[0].cause, shown[0].more.len()), (1, Cause::Single, 0));
    assert_eq!(shown[0].first.rule, "disk-95");
    assert_eq!(shown[0].first.check.level, Level::Fail);
    assert_eq!(shown[0].first.subject, Subject::Server);
}

#[test]
fn a_line_has_the_words_of_its_rule_the_labels_the_value_and_the_fix() {
    let rules = default_rules();
    let mut store = Store::standard();
    let cert = key("mail.cert.days", &[("server", "srv-1")]);
    store.push(&cert, Kind::Gauge, NOW, 2.4).unwrap();
    let (state, events) = step(&store, &rules, &AlertState::default(), 0);
    assert_eq!(events.len(), 2, "14 and 3 days");
    let name_of = |label: &str, value: &str| (label == "server" && value == "srv-1").then(|| "Mail server".to_string());
    let amount = |_, value: f64| format!("{value:.0} days");
    let shown = incidents(&state, &rules, &Places::default(), NOW, Speech { name_of: &name_of, amount: &amount });
    assert_eq!(shown.len(), 1);
    let check = &shown[0].first.check;
    assert_eq!(check.id, "alert:cert-3:server=srv-1");
    assert_eq!(check.words.key, "azworkspace-alert-cert-3");
    assert_eq!(check.words.get("server"), Some("Mail server"));
    assert_eq!(check.words.get("value"), Some("2 days"));
    assert_eq!(check.words.get("limit"), Some("3 days"));
    assert_eq!(check.fix, Some(Fix::GetCertificate));
    assert_eq!(shown[0].first.subject, Subject::Mail);
}

#[test]
fn the_worst_line_is_first_and_of_two_as_bad_the_newest() {
    let rules = vec![disk_rule(), rule("mem", "server.mem.used.pct", over(90.0), 0, Severity::Note), rule("cpu", "server.cpu.pct", over(90.0), 0, Severity::Critical)];
    let mut store = Store::standard();
    let mut state = AlertState::default();
    let of = |metric: &str, server: &str| key(metric, &[("server", server)]);
    for (m, one) in [disk("a"), of("server.cpu.pct", "a"), of("server.mem.used.pct", "a"), disk("b")].iter().enumerate() {
        at(&mut store, one, m as u64, 95.0);
        state = step(&store, &rules, &state, m as u64).0;
    }
    let shown: Vec<(String, String)> = lines(&state, &rules, NOW + 180).iter().map(|line| (line.first.rule.clone(), line.first.key.label("server").unwrap().to_string())).collect();
    let want = [("cpu", "a"), ("disk", "b"), ("disk", "a"), ("mem", "a")].map(|(rule, server)| (rule.to_string(), server.to_string()));
    assert_eq!(shown, want);
}

#[test]
fn the_history_is_capped_and_keeps_the_newest() {
    let mut state = AlertState::default();
    let about = AlertId { rule: "r".to_string(), key: disk("a") };
    for i in 0..(HISTORY_MAX + 50) {
        silence(&mut state, About::Alert(about.clone()), Covers::Alerts(vec![about.clone()]), End::Mended, i as u64).unwrap();
    }
    assert_eq!(state.log.len(), HISTORY_MAX);
    assert_eq!(state.log.last().unwrap().t as usize, HISTORY_MAX + 49);
}

#[test]
fn every_shipped_rule_asks_for_a_metric_that_exists_and_a_fix_that_exists() {
    let mut ids: Vec<&str> = Vec::new();
    for d in &DEFAULTS {
        assert!(azlin_metrics::model::info(d.metric).is_some(), "{} asks for {}", d.id, d.metric);
        assert!(!ids.contains(&d.id), "{} twice", d.id);
        ids.push(d.id);
        if let Some(fix) = d.fix {
            assert!(matches!(fix, Fix::RestartService | Fix::OpenPorts | Fix::AddDnsRecords | Fix::GetCertificate), "{}", d.id);
        }
    }
    for rule in default_rules() {
        // a state has a fault, a number a limit
        let is_state = azlin_metrics::model::info(&rule.metric).unwrap().kind == Kind::State;
        assert_eq!(matches!(rule.when, Condition::Fault(fault) if faults_of(&rule.metric).contains(&fault)), is_state, "{}", rule.id);
    }
    assert_eq!(default_rules().len(), DEFAULTS.len());
}

#[test]
fn the_rules_the_task_asks_for_are_there() {
    let ids: Vec<String> = default_rules().into_iter().map(|r| r.id).collect();
    for wanted in ["disk-85", "disk-95", "cert-14", "cert-3", "queue-growing", "port-closed-server", "sync-lag-1h", "drift"] {
        assert!(ids.iter().any(|i| i == wanted), "{wanted}");
    }
}

#[test]
fn a_point_with_a_time_in_the_future_is_not_the_newest_one() {
    let mut store = Store::standard();
    store.push(&disk("web-1"), Kind::Gauge, 4_102_444_800, 10.0).unwrap();
    store.set_clock(NOW);
    at(&mut store, &disk("web-1"), 0, 97.0);
    let (state, events) = step(&store, &[disk_rule()], &AlertState::default(), 0);
    assert_eq!((events.len(), state.active.len()), (1, 1), "{events:?}");
}
