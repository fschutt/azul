//! The alert state machine: for how long, clearing, flapping, silence, acknowledge, stale series and
//! the lines of the check list.

use azlin_metrics::{Filter, Key, Kind, Store};

use super::{
    alerts::*,
    num::Num,
    rules::{default_rules, DEFAULTS},
    testkit::{fill, key, NOW},
};
use crate::checks::{Fix, Level};

fn rule(id: &str, metric: &str, op: Op, value: f64, for_seconds: u64, severity: Severity) -> Rule {
    Rule { id: id.to_string(), name: None, metric: metric.to_string(), filters: Vec::new(), op, value: Num::of(value), window: 0, for_seconds, severity, fix: None, group: None, enabled: true }
}

fn disk(server: &str) -> Key {
    key("server.disk.used.pct", &[("server", server), ("mount", "/")])
}

/// One point at minute `m` (from NOW) with value `v`.
fn at(store: &mut Store, k: &Key, m: u64, v: f64) {
    store.push(k, Kind::Gauge, NOW + m * 60, v).unwrap();
}

fn step(store: &Store, rules: &[Rule], state: &AlertState, minute: u64) -> (AlertState, Vec<Event>) {
    evaluate(store, rules, state, NOW + minute * 60)
}

#[test]
fn a_condition_has_to_hold_for_the_whole_time_before_the_alert_fires() {
    let rules = vec![rule("disk-85", "server.disk.used.pct", Op::Gt, 85.0, 600, Severity::Look)];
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
    assert_eq!(state.history.len(), 1);
}

#[test]
fn a_dip_before_the_time_is_up_starts_the_count_again() {
    let rules = vec![rule("r", "server.disk.used.pct", Op::Gt, 85.0, 600, Severity::Look)];
    let k = disk("a");
    let mut store = Store::standard();
    let mut state = AlertState::default();
    for m in 0..30u64 {
        let v = if m == 8 { 50.0 } else { 90.0 };
        at(&mut store, &k, m, v);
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
    let rules = vec![rule("r", "server.disk.used.pct", Op::Gt, 85.0, 0, Severity::Look)];
    let k = disk("a");
    let mut store = Store::standard();
    let mut state = AlertState::default();
    let mut all: Vec<(u64, Event)> = Vec::new();
    // high for 10 minutes, a 3 minute dip, high again, then low for good
    for m in 0..40u64 {
        let v = if (10..13).contains(&m) || m >= 25 { 50.0 } else { 90.0 };
        at(&mut store, &k, m, v);
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        all.extend(events.into_iter().map(|e| (m, e)));
    }
    let kinds: Vec<(u64, EventKind)> = all.iter().map(|(m, e)| (*m, e.kind)).collect();
    // fired at 0 once, the dip of 3 minutes did not clear it, it cleared 5 minutes after minute 25
    assert_eq!(kinds, vec![(0, EventKind::Fired), (30, EventKind::Resolved)]);
    assert!(state.active.is_empty());
    assert_eq!(state.history.iter().map(|c| c.what).collect::<Vec<_>>(), vec![What::Fired, What::Resolved]);
}

#[test]
fn an_alert_that_fires_again_inside_the_flap_window_does_not_notify_again() {
    let rules = vec![rule("r", "server.disk.used.pct", Op::Gt, 85.0, 0, Severity::Look)];
    let k = disk("a");
    let mut store = Store::standard();
    let mut state = AlertState::default();
    let mut fired: Vec<(u64, bool)> = Vec::new();
    // high, low for 10 minutes (cleared), high again 5 minutes later: inside half an hour
    for m in 0..40u64 {
        let v = if (5..15).contains(&m) { 50.0 } else { 90.0 };
        at(&mut store, &k, m, v);
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        fired.extend(events.iter().filter(|e| e.kind == EventKind::Fired).map(|e| (m, e.notify)));
    }
    assert_eq!(fired, vec![(0, true), (15, false)], "two fires, one notification");
    // the history still has both
    assert_eq!(state.history.iter().filter(|c| c.what == What::Fired).count(), 2);
}

#[test]
fn the_flap_guard_lets_a_later_alert_notify_again() {
    let rules = vec![rule("r", "server.disk.used.pct", Op::Gt, 85.0, 0, Severity::Look)];
    let k = disk("a");
    let mut store = Store::standard();
    let mut state = AlertState::default();
    let mut notified = 0;
    for m in 0..120u64 {
        let v = if (5..60).contains(&m) { 50.0 } else { 90.0 };
        at(&mut store, &k, m, v);
        let (next, events) = step(&store, &rules, &state, m);
        state = next;
        notified += events.iter().filter(|e| e.kind == EventKind::Fired && e.notify).count();
    }
    assert_eq!(notified, 2, "the second fire is an hour after the first");
}

#[test]
fn a_silence_keeps_the_line_and_the_notification_away_until_it_ends() {
    let rules = vec![rule("r", "server.disk.used.pct", Op::Gt, 85.0, 0, Severity::Broken)];
    let (a, b) = (disk("a"), disk("b"));
    let mut store = Store::standard();
    let mut state = AlertState::default();
    silence(&mut state, Some("r"), &[("server".to_string(), "a".to_string())], NOW, 3600).unwrap();
    for m in 0..3 {
        at(&mut store, &a, m, 99.0);
        at(&mut store, &b, m, 99.0);
    }
    let (next, events) = step(&store, &rules, &state, 2);
    state = next;
    let notified: Vec<&str> = events.iter().filter(|e| e.notify).map(|e| e.key.label("server").unwrap()).collect();
    assert_eq!(notified, ["b"], "server a is silenced");
    let shown = lines(&state, &rules, NOW + 2 * 60, &|_, _| None);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].key.label("server"), Some("b"));
    // the silence ends: the alert of a is still firing and now has its line
    let later = NOW + 3601;
    let shown = lines(&state, &rules, later, &|_, _| None);
    assert_eq!(shown.len(), 2);
    let (next, _) = evaluate(&store, &rules, &state, later);
    assert!(next.silences.is_empty(), "an ended silence is dropped");
}

#[test]
fn the_silence_is_capped_in_number_and_in_time() {
    let mut state = AlertState::default();
    for i in 0..SILENCES_MAX {
        silence(&mut state, None, &[("n".to_string(), i.to_string())], NOW, 60).unwrap();
    }
    assert_eq!(silence(&mut state, None, &[], NOW, 60).unwrap_err().key, "azworkspace-monitor-limit-silences");
    let mut state = AlertState::default();
    silence(&mut state, None, &[], NOW, u64::MAX).unwrap();
    assert_eq!(state.silences[0].until, NOW + SILENCE_MAX_SECONDS);
    unsilence(&mut state, 0);
    assert!(state.silences.is_empty());
    unsilence(&mut state, 5);
}

#[test]
fn an_acknowledged_alert_stays_in_the_list_and_sends_nothing_more() {
    let rules = vec![rule("r", "server.disk.used.pct", Op::Gt, 85.0, 0, Severity::Broken)];
    let k = disk("a");
    let mut store = Store::standard();
    at(&mut store, &k, 0, 99.0);
    let (mut state, _) = step(&store, &rules, &AlertState::default(), 0);
    assert!(!acknowledge(&mut state, "other", &k, NOW));
    assert!(acknowledge(&mut state, "r", &k, NOW));
    let shown = lines(&state, &rules, NOW, &|_, _| None);
    assert_eq!(shown.len(), 1);
    assert!(shown[0].acked);
    assert_eq!(shown[0].check.level, Level::Fail, "acknowledged is not fixed");
    assert_eq!(state.history.last().unwrap().what, What::Acked);
}

#[test]
fn a_series_with_no_new_points_keeps_its_alert_and_does_not_clear_it() {
    let rules = vec![rule("r", "server.disk.used.pct", Op::Gt, 85.0, 0, Severity::Look)];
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
fn an_alert_of_a_rule_that_is_turned_off_or_of_a_series_that_is_gone_is_dropped() {
    let mut rules = vec![rule("r", "server.disk.used.pct", Op::Gt, 85.0, 0, Severity::Look)];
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
    let mut r = rule("r", "mail.port.closed", Op::Ge, 1.0, 0, Severity::Broken);
    r.filters = vec![Filter::Eq("from".to_string(), "server".to_string())];
    let mut store = Store::standard();
    for from in ["server", "app"] {
        let k = key("mail.port.closed", &[("server", "a"), ("port", "25"), ("from", from)]);
        store.push(&k, Kind::State, NOW, 1.0).unwrap();
    }
    let (state, events) = evaluate(&store, &[r], &AlertState::default(), NOW);
    assert_eq!(events.len(), 1);
    assert_eq!(state.active[0].key.label("from"), Some("server"));
}

#[test]
fn a_queue_that_rises_by_more_than_the_limit_over_the_window_fires() {
    let mut r = rule("queue", "mail.queue.length", Op::RisesBy, 10.0, 0, Severity::Look);
    r.window = 1800;
    let k = key("mail.queue.length", &[("server", "a")]);
    let mut store = Store::standard();
    let mut first_fire = None;
    let mut state = AlertState::default();
    for m in 0..90u64 {
        // flat at 5 for an hour, then it grows by 1 a minute
        let v = if m < 60 { 5.0 } else { 5.0 + (m - 59) as f64 };
        at(&mut store, &k, m, v);
        let (next, events) = step(&store, &[r.clone()], &state, m);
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
    let (_, events) = evaluate(&short, &[r], &AlertState::default(), NOW);
    assert!(events.is_empty());
}

#[test]
fn the_same_inputs_always_give_the_same_answer() {
    let rules = default_rules();
    let mut store = Store::standard();
    fill(&mut store, &disk("a"), Kind::Gauge, NOW, 30, |_| 97.0);
    fill(&mut store, &key("mail.cert.days", &[("server", "a")]), Kind::Gauge, NOW, 30, |_| 2.0);
    let one = evaluate(&store, &rules, &AlertState::default(), NOW);
    let two = evaluate(&store, &rules, &AlertState::default(), NOW);
    assert_eq!(one.0, two.0);
    assert_eq!(one.1, two.1);
    // and what is saved and loaded gives the same next step
    let saved: AlertState = serde_json::from_str(&serde_json::to_string(&one.0).unwrap()).unwrap();
    assert_eq!(saved, one.0);
    assert_eq!(evaluate(&store, &rules, &saved, NOW + 60).0, evaluate(&store, &rules, &one.0, NOW + 60).0);
}

#[test]
fn of_the_rules_of_one_group_only_the_worst_has_a_line() {
    let rules = default_rules();
    let mut store = Store::standard();
    fill(&mut store, &disk("a"), Kind::Gauge, NOW, 30, |_| 97.0);
    let (state, _) = evaluate(&store, &rules, &AlertState::default(), NOW);
    assert_eq!(state.active.len(), 2, "both rules of the group hold");
    let shown = lines(&state, &rules, NOW, &|_, _| None);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].rule, "disk-95");
    assert_eq!(shown[0].check.level, Level::Fail);
    assert_eq!(shown[0].area, "servers");
}

#[test]
fn a_line_has_the_words_of_its_rule_the_labels_the_value_and_the_fix() {
    let rules = default_rules();
    let mut store = Store::standard();
    let cert = key("mail.cert.days", &[("server", "srv-1")]);
    store.push(&cert, Kind::Gauge, NOW, 2.4).unwrap();
    let (state, events) = evaluate(&store, &rules, &AlertState::default(), NOW);
    assert_eq!(events.len(), 2, "14 and 3 days");
    let name_of = |label: &str, value: &str| (label == "server" && value == "srv-1").then(|| "Mail server".to_string());
    let shown = lines(&state, &rules, NOW, &name_of);
    assert_eq!(shown.len(), 1);
    let check = &shown[0].check;
    assert_eq!(check.id, "alert:cert-3:server=srv-1");
    assert_eq!(check.words.key, "azworkspace-alert-cert-3");
    assert_eq!(check.words.get("server"), Some("Mail server"));
    assert_eq!(check.words.get("value"), Some("2 d"));
    assert_eq!(check.words.get("limit"), Some("3 d"));
    assert_eq!(check.fix, Some(Fix::GetCertificate));
    assert_eq!(shown[0].area, "mail");
}

#[test]
fn the_history_and_the_active_list_are_capped() {
    let mut state = AlertState::default();
    let k = disk("a");
    for i in 0..(HISTORY_MAX + 50) {
        acknowledge(&mut state, "r", &k, i as u64);
    }
    assert!(state.history.is_empty(), "nothing is firing, so nothing was acknowledged");
    state.active.push(Active { rule: "r".into(), key: k.clone(), phase: Phase::Firing, since: 0, fired_at: 0, acked: None, notified: false, value: Num::of(1.0), last_seen: 0 });
    for i in 0..(HISTORY_MAX + 50) {
        acknowledge(&mut state, "r", &k, i as u64);
    }
    assert_eq!(state.history.len(), HISTORY_MAX);
    assert_eq!(state.history.last().unwrap().t as usize, HISTORY_MAX + 49, "the newest are kept");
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
        // a state is 0, 1 or 2: a rule on a state asks for one of those
        let kind = azlin_metrics::model::info(d.metric).unwrap().kind;
        if kind == Kind::State {
            assert!((0.0..=2.0).contains(&d.value), "{}", d.id);
        }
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
fn the_area_of_an_alert_follows_its_metric() {
    for (metric, area) in [("server.cpu.pct", "servers"), ("pages.down", "servers"), ("runner.offline", "servers"), ("mail.queue.length", "mail"), ("drive.failed.files", "mail"), ("domain.expiry.days", "domains"), ("mail.dns.drift", "domains"), ("storage.used.pct", "settings"), ("workspace.members.count", "overview")] {
        assert_eq!(area_of(metric), area, "{metric}");
    }
    assert_eq!(labels_text(&disk("a")), "mount=/,server=a");
}
