use azlin_metrics::{journal::Journal, model::CATALOG, store::Point, Key, Kind, Limits, Retention, Store};

use super::*;
use crate::metrics::{
    alerts::{evaluate, AlertState, EventKind, Places, Severity},
    condition::Fault,
    rules::default_rules,
    testkit::NOW,
};

const DISK: &str = "server.disk.used.pct";

fn over(value: f64) -> Condition {
    Condition::Over(Num::of(value))
}

fn rises(by: f64, within: u64) -> Condition {
    Condition::Rises { by: Num::of(by), within }
}

fn rule(when: Condition, for_seconds: u64) -> Rule {
    Rule { when, for_seconds, ..draft(DISK, "Disk").unwrap() }
}

fn key(metric: &str, server: &str) -> Key {
    Key::new(metric, &[("server", server)], &Limits::default()).unwrap()
}

/// Numbers a minute apart that end now.
fn store(values: &[f64]) -> Store {
    let mut store = Store::standard();
    let start = NOW - (values.len() as u64 - 1) * 60;
    for (at, value) in values.iter().enumerate() {
        store.push(&key(DISK, "a"), Kind::Gauge, start + at as u64 * 60, *value).unwrap();
    }
    store
}

fn code(result: Outcome<()>) -> String {
    result.err().map_or_else(|| "ok".to_string(), |words| words.key.to_string())
}

#[test]
fn every_metric_has_a_draft_that_may_be_saved() {
    let settings = Settings::default();
    for metric in CATALOG {
        let rule = draft(metric.name, "Mine").unwrap();
        assert_eq!(code(check(&rule, &settings)), "ok", "{}", metric.name);
    }
    assert!(draft("no.such.metric", "x").is_none());
}

#[test]
fn a_rule_that_is_not_fit_is_told_by_its_field() {
    let settings = Settings::default();
    let good = rule(over(80.0), 600);
    let many: Vec<Filter> = (0..9).map(|at| Filter::Has(format!("l{at}"))).collect();
    let cases = [
        (Rule { metric: "cpu".to_string(), ..good.clone() }, "azworkspace-monitor-metric-invalid"),
        (Rule { name: None, ..good.clone() }, "azworkspace-monitor-rule-name"),
        (Rule { name: Some("  ".to_string()), ..good.clone() }, "azworkspace-monitor-rule-name"),
        (Rule { name: Some("x".repeat(61)), ..good.clone() }, "azworkspace-monitor-limit-title"),
        (Rule { filters: many, ..good.clone() }, "azworkspace-monitor-limit-filters"),
        (Rule { filters: vec![Filter::Eq("Server".to_string(), "a".to_string())], ..good.clone() }, "azworkspace-monitor-rule-filter"),
        (Rule { filters: vec![Filter::Eq("server".to_string(), "a\nb".to_string())], ..good.clone() }, "azworkspace-monitor-rule-filter"),
        (Rule { when: over(100.0), ..good.clone() }, "azworkspace-monitor-rule-value"),
        (Rule { when: over(-1.0), ..good.clone() }, "azworkspace-monitor-rule-value"),
        (Rule { when: Condition::Under(Num::of(0.0)), ..good.clone() }, "azworkspace-monitor-rule-value"),
        (Rule { when: Condition::Fault(Fault::Any), ..good.clone() }, "azworkspace-monitor-rule-value"),
        (Rule { when: rises(5.0, 0), ..good.clone() }, "azworkspace-monitor-rule-window"),
        (Rule { for_seconds: 47 * 3600 + 1, ..good.clone() }, "azworkspace-monitor-rule-long"),
        (Rule { when: rises(5.0, 40 * 3600), for_seconds: 8 * 3600, ..good.clone() }, "azworkspace-monitor-rule-long"),
        (Rule { when: over(1.0), ..draft("server.reach.down", "x").unwrap() }, "azworkspace-monitor-rule-state"),
        (Rule { when: Condition::Fault(Fault::Any), ..draft("server.reach.down", "x").unwrap() }, "azworkspace-monitor-rule-state"),
        (Rule { when: over(1.0), ..draft("server.net.rx.bytes", "x").unwrap() }, "azworkspace-monitor-rule-counter"),
        (Rule { scope: Scope::Only(Vec::new()), ..good.clone() }, "azworkspace-monitor-rule-scope"),
        (Rule { scope: Scope::Only(vec!["a".to_string(); 51]), ..good.clone() }, "azworkspace-monitor-rule-scope"),
        (Rule { scope: Scope::Only(vec!["a".to_string()]), ..draft("workspace.members.count", "x").unwrap() }, "azworkspace-monitor-rule-scope"),
    ];
    for (rule, want) in cases {
        assert_eq!(code(check(&rule, &settings)), want);
    }
    assert_eq!(code(check(&Rule { for_seconds: 47 * 3600, ..good }, &settings)), "ok");
}

/// The shipped rules must pass the check that a copy of them has to pass.
#[test]
fn a_shipped_rule_can_be_copied_and_the_copy_changed() {
    let mut monitor = Monitor::default();
    for shipped in default_rules() {
        let id = monitor.duplicate_rule(&shipped.id, "Mine").unwrap_or_else(|words| panic!("{}: {words:?}", shipped.id));
        let copy = monitor.rules().into_iter().find(|rule| rule.id == id).unwrap();
        assert_eq!((copy.metric, copy.when, copy.name.as_deref()), (shipped.metric, shipped.when, Some("Mine")));
        monitor.delete_rule(&id).unwrap();
    }
    let id = monitor.duplicate_rule("disk-85", " Small disk\t").unwrap();
    let mut mine = monitor.rules().into_iter().find(|rule| rule.id == id).unwrap();
    assert_eq!(mine.name.as_deref(), Some("Small disk"));
    mine.when = over(70.0);
    monitor.change_rule(mine).unwrap();
    assert_eq!(monitor.custom_rules[0].when, over(70.0));
    assert_eq!(the(&monitor, "disk-85").when, over(85.0), "the shipped one is as it was");
}

fn the(monitor: &Monitor, id: &str) -> Rule {
    monitor.rules().into_iter().find(|rule| rule.id == id).unwrap()
}

#[test]
fn a_shipped_rule_can_be_changed_and_put_back_and_not_deleted() {
    let mut monitor = Monitor::default();
    for shipped in default_rules() {
        monitor.change_rule(shipped.clone()).unwrap_or_else(|words| panic!("{}: {words:?}", shipped.id));
    }
    assert!(monitor.is_default(), "a rule that is as it ships is not kept");
    monitor.set_rule_enabled("disk-85", false);
    let only_a = Scope::Only(vec!["a".to_string()]);
    monitor.change_rule(Rule { when: over(70.0), for_seconds: 1800, scope: only_a.clone(), severity: Severity::Note, tell: Tell::Nobody, ..the(&monitor, "disk-85") }).unwrap();
    let changed = the(&monitor, "disk-85");
    assert_eq!((changed.when, changed.for_seconds, changed.scope, changed.severity, changed.tell), (over(70.0), 1800, only_a, Severity::Note, Tell::Nobody));
    assert_eq!((changed.name, changed.group.as_deref(), changed.enabled), (None, Some("disk"), false), "a change does not turn it on");
    assert!(monitor.is_changed("disk-85") && !monitor.is_changed("disk-95"));
    let saved: Monitor = serde_json::from_str(&serde_json::to_string(&monitor).unwrap()).unwrap();
    assert_eq!(saved, monitor);
    monitor.reset_rule("disk-85").unwrap();
    assert_eq!((the(&monitor, "disk-85").when, monitor.changed.len(), monitor.off.len()), (over(85.0), 0, 1));
    assert_eq!(code(monitor.delete_rule("disk-85")), "azworkspace-monitor-no-rule");
    assert_eq!(code(monitor.reset_rule("mine")), "azworkspace-monitor-no-rule");
    assert_eq!(code(monitor.change_rule(Rule { id: "gone".to_string(), ..rule(over(80.0), 0) })), "azworkspace-monitor-no-rule");
}

/// What a person can choose for a new rule can be saved, and nothing is offered that this app cannot read.
#[test]
fn every_metric_that_is_offered_makes_a_rule() {
    let settings = Settings::default();
    for subject in [Subject::Server, Subject::Mail, Subject::Domain, Subject::Website, Subject::Runner] {
        let offered = metrics_of(subject);
        assert!(!offered.is_empty(), "{subject:?}");
        for metric in offered {
            assert_eq!(Subject::of(metric), subject);
            assert_eq!(code(check(&draft(metric, "Mine").unwrap(), &settings)), "ok", "{metric}");
        }
    }
}

#[test]
fn there_are_at_most_fifty_own_rules_and_each_has_its_own_id() {
    let mut monitor = Monitor::default();
    let ids: std::collections::HashSet<String> = (0..LIMITS.rules).map(|_| monitor.add_rule(rule(over(80.0), 0)).unwrap()).collect();
    assert_eq!(ids.len(), 50);
    assert_eq!(code(monitor.add_rule(rule(over(80.0), 0)).map(|_| ())), "azworkspace-monitor-limit-rules");
}

#[test]
fn an_alert_starts_anew_when_its_rule_asks_something_else() {
    let mut monitor = Monitor::default();
    let id = monitor.add_rule(rule(over(80.0), 0)).unwrap();
    let store = store(&[90.0; 5]);
    let judge = |monitor: &mut Monitor| {
        let (state, events) = evaluate(&store, &monitor.rules(), &Places::default(), &monitor.alerts, NOW);
        monitor.alerts = state;
        events.iter().filter(|event| event.rule == id && event.kind == EventKind::Fired).count()
    };
    assert_eq!((judge(&mut monitor), judge(&mut monitor)), (1, 0));
    let mut mine = monitor.custom_rules[0].clone();
    mine.name = Some("Other name".to_string());
    mine.severity = Severity::Critical;
    monitor.change_rule(mine.clone()).unwrap();
    let active = |monitor: &Monitor| monitor.alerts.active.iter().filter(|active| active.rule == id).count();
    assert_eq!(active(&monitor), 1, "another name is no other question");
    mine.when = over(95.0);
    monitor.change_rule(mine).unwrap();
    assert_eq!((active(&monitor), judge(&mut monitor), active(&monitor)), (0, 0, 0));
    monitor.delete_rule(&id).unwrap();
    assert!(monitor.custom_rules.is_empty());
}

/// What the page promises ("would have told you 3 times") is what the rule does: the same numbers, minute by minute, through the rule itself.
#[test]
fn the_rehearsal_says_what_the_rule_would_have_done() {
    let mut seed = 5u64;
    let mut dice = |end: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % end
    };
    let (mut fired_somewhere, mut quiet_somewhere) = (0, 0);
    for round in 0..60 {
        // A value that stays above or below the limit for a while.
        let mut values = Vec::new();
        while values.len() < 700 {
            let level = if dice(2) == 0 { 60.0 } else { 90.0 };
            for _ in 0..1 + dice(if round % 2 == 0 { 8 } else { 60 }) {
                values.push(level + dice(10) as f64 / 10.0);
            }
        }
        values.truncate(700);
        let whole = store(&values);
        let points: Vec<Point> = whole.get(&key(DISK, "a")).unwrap().raw.clone();
        for when in [over(80.0), Condition::Under(Num::of(60.45)), rises(20.0, 600)] {
            for for_seconds in [0, 300, 1_200] {
                let rule = Rule { id: "mine".to_string(), ..rule(when, for_seconds) };
                let (mut state, mut told) = (AlertState::default(), 0);
                let mut grown = Store::standard();
                for point in &points {
                    grown.push(&key(DISK, "a"), Kind::Gauge, point.t, point.v).unwrap();
                    let (next, events) = evaluate(&grown, std::slice::from_ref(&rule), &Places::default(), &state, point.t);
                    told += u32::try_from(events.iter().filter(|event| event.kind == EventKind::Fired && event.notify).count()).unwrap();
                    state = next;
                }
                let said = rehearse(&whole, &rule, NOW);
                assert_eq!((said.told, said.lines), (told, 1), "{when:?} for {for_seconds} s in round {round}");
                *(if told > 0 { &mut fired_somewhere } else { &mut quiet_somewhere }) += 1;
            }
        }
    }
    assert!(fired_somewhere > 100 && quiet_somewhere > 5, "{fired_somewhere} {quiet_somewhere}: the test sees both");
}

#[test]
fn a_rule_without_numbers_says_so_and_numbers_older_than_a_week_do_not_count() {
    let rule_of = |metric: &str| draft(metric, "x").unwrap();
    assert_eq!(rehearse(&Store::standard(), &rule_of(DISK), NOW), Rehearsal::default());
    let mut store = store(&[90.0; 30]);
    let said = rehearse(&store, &rule(over(80.0), 0), NOW);
    assert_eq!(said, Rehearsal { lines: 1, told: 1, from: NOW - 29 * 60, to: NOW });
    assert_eq!(rehearse(&store, &rule(over(80.0), 0), NOW + 8 * 86_400).lines, 0);
    // Six days ago the numbers are quarters of an hour: one that was full for the whole time, and one that was full for a minute of it.
    for (day, minutes) in [(6u64, 30u64), (4, 1)] {
        for minute in 0..45 {
            store.push(&key(DISK, "a"), Kind::Gauge, NOW - day * 86_400 + minute * 60, if minute < minutes { 90.0 } else { 10.0 }).unwrap();
        }
    }
    store.compact(NOW);
    assert_eq!(rehearse(&store, &rule(over(80.0), 0), NOW).told, 3);
    assert_eq!(rehearse(&store, &rule(over(80.0), 600), NOW).told, 2, "a minute is not ten");
}

#[test]
fn the_minutes_are_kept_as_long_as_a_rule_needs_them() {
    let mut monitor = Monitor::default();
    // The shipped rule about a restart waits for a day.
    assert_eq!(monitor.set_keep(3_600, 30 * 86_400, 365 * 86_400), [25 * 3_600, 30 * 86_400, 365 * 86_400]);
    monitor.set_rule_enabled("reboot-needed", false);
    let kept = monitor.set_keep(3_600, 30 * 86_400, 365 * 86_400);
    assert!(kept[0] < 3 * 3_600, "{kept:?}");
    assert_eq!(monitor.set_keep(u64::MAX, 0, 0), [7 * 86_400, 7 * 86_400, 30 * 86_400], "the bounds");
    assert_eq!(monitor.settings.retention().1, Vec::<&str>::new(), "what is saved is inside them");
}

#[test]
fn the_cost_that_is_shown_is_the_size_of_the_file() {
    let dir = std::env::temp_dir().join(format!("azlin-own-rules-{}-{NOW}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("metrics.azm");
    let settings = Settings { raw_keep: 3_600, mid_keep: 86_400, long_keep: 30 * 86_400, ..Settings::default() };
    let retention: Retention = settings.retention().0;
    let (mut journal, _) = Journal::open(&path, &Limits::default(), retention).unwrap();
    for minute in (0..31 * 1_440u64).rev() {
        for server in ["a", "b", "c", "d", "e", "f", "g", "h"] {
            journal.store.push(&key(DISK, server), Kind::Gauge, NOW - minute * 60, 50.0).unwrap();
        }
        if minute % 720 == 0 {
            journal.store.compact(NOW - minute * 60);
        }
    }
    journal.compact(NOW).unwrap();
    let size = std::fs::metadata(&path).unwrap().len();
    let said: u64 = cost(&settings, 8).iter().sum();
    assert!(said.abs_diff(size) * 5 < size, "{said} said, {size} on the disk");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_choices_hold_the_shipped_keep_times() {
    let shipped = Settings::default();
    for (tier, keep) in [shipped.raw_keep, shipped.mid_keep, shipped.long_keep].into_iter().enumerate() {
        let choices = keep_choices(tier);
        assert!(choices.contains(&keep) && choices.len() == 4, "{choices:?}");
    }
}
