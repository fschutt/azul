use super::*;
use crate::{has_id, ws_monitor_scenes};

/// A manager whose workspace window is in the scene `name`.
fn manager_in(name: &str) -> Manager {
    let (config, _) = azul_appkit::azlin_config::AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true}}"#);
    let mut m = Manager::for_test(std::path::PathBuf::from("/tmp/azlin-test/config.json"), config.updates);
    ws_monitor_scenes::apply(&mut m.ws, name);
    m
}

fn page_of(m: &Manager) -> Dom {
    page(m, &RefAny::new(0u8), &m.ws.lines())
}

fn firing(m: &Manager) -> Vec<String> {
    m.ws.lines().into_iter().map(|l| l.id).filter(|id| id.starts_with("alert:")).collect()
}

/// The active alert of `rule`, with its key.
fn active_of(m: &Manager, rule: &str) -> Active {
    m.ws.monitor.engine.alerts.active.iter().find(|a| a.rule == rule).cloned().expect("the alert of the scene")
}

#[test]
fn a_rule_is_read_as_a_sentence_with_its_number_and_its_time() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-alerts");
    let rules = &m.ws.monitor.engine.rules;
    let disk = condition(rules.iter().find(|r| r.id == "disk-85").expect("a shipped rule"));
    assert!(disk.contains("Disk used") && disk.contains('>') && disk.contains("85 %") && disk.contains("10 minutes"), "{disk}");
    let queue = condition(rules.iter().find(|r| r.id == "queue-growing").expect("a shipped rule"));
    assert!(queue.contains("rises by") && queue.contains("30 minutes"), "{queue}");
    // a rule that holds at once says no time
    let cert = condition(rules.iter().find(|r| r.id == "cert-14").expect("a shipped rule"));
    assert!(!cert.contains("minute"), "{cert}");
}

#[test]
fn the_history_of_the_scene_has_two_alerts_that_fire_and_a_third_that_came_and_went() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-alerts");
    assert_eq!(firing(&m).len(), 2, "{:?}", firing(&m));
    let history = &m.ws.monitor.engine.alerts.history;
    let did = |rule: &str, what: What| history.iter().any(|c| c.rule == rule && c.what == what);
    assert!(did("disk-85", What::Fired) && did("cert-14", What::Fired));
    assert!(did("queue-growing", What::Fired) && did("queue-growing", What::Resolved));
}

#[test]
fn the_page_has_what_fires_the_rules_and_the_history_and_a_button_for_each_thing_to_do() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-alerts");
    let dom = page_of(&m);
    for id in ["workspace-page-alerts", "workspace-alerts-summary", "workspace-alerts-firing", "workspace-alerts-rules", "workspace-alerts-history"] {
        assert!(has_id(&dom, id), "{id}");
    }
    for rule in ["disk-85", "cert-14"] {
        assert!(has_id(&dom, &format!("workspace-alert-{rule}")), "{rule}");
        assert!(has_id(&dom, &format!("workspace-alert-ack-{rule}")), "{rule}");
        assert!(has_id(&dom, &format!("workspace-alert-silence-{rule}-0")), "{rule}");
        assert!(has_id(&dom, &format!("workspace-alert-silence-{rule}-1")), "{rule}");
    }
    // only the rule that has a fix offers it
    assert!(has_id(&dom, "workspace-alert-fix-cert-14"));
    assert!(!has_id(&dom, "workspace-alert-fix-disk-85"));
    // every rule can be turned off
    for rule in &m.ws.monitor.engine.rules {
        assert!(has_id(&dom, &format!("workspace-rule-{}", rule.id)), "{}", rule.id);
    }
}

#[test]
fn a_quiet_workspace_says_so() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-empty");
    assert!(firing(&m).is_empty());
    let dom = page_of(&m);
    assert!(has_id(&dom, "workspace-alerts-firing"));
    assert!(!has_id(&dom, "workspace-alert-ack-disk-85"));
    assert!(has_id(&dom, "workspace-alerts-history"));
}

#[test]
fn an_alert_that_was_seen_stays_in_the_list_and_loses_its_button() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let disk = active_of(&m, "disk-85");
    let mut out = Vec::new();
    ws_monitor::reduce(&mut m.ws, MonitorAct::Ack("disk-85".to_string(), disk.key.clone()), &mut out);
    assert!(out.iter().any(|e| matches!(e, crate::ws_actions::Effect::Save)));
    assert_eq!(firing(&m).len(), 2, "seen is not gone");
    let dom = page_of(&m);
    assert!(!has_id(&dom, "workspace-alert-ack-disk-85"));
    assert!(has_id(&dom, "workspace-alert-ack-cert-14"));
    assert!(m.ws.monitor.engine.alerts.history.last().is_some_and(|c| c.what == What::Acked));
    assert!(active_of(&m, "disk-85").acked.is_some());
}

#[test]
fn a_silence_takes_the_line_away_for_a_time_and_the_page_lists_it_until_it_is_ended() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let disk = active_of(&m, "disk-85");
    let mut out = Vec::new();
    ws_monitor::reduce(&mut m.ws, MonitorAct::Silence("disk-85".to_string(), disk.key.clone(), 3600), &mut out);
    assert_eq!(firing(&m).len(), 1, "{:?}", firing(&m));
    let dom = page_of(&m);
    assert!(has_id(&dom, "workspace-alerts-silences"));
    assert!(has_id(&dom, "workspace-alert-unsilence-0"));
    assert!(!has_id(&dom, "workspace-alert-silence-disk-85-0"), "a silenced alert has no more buttons");
    ws_monitor::reduce(&mut m.ws, MonitorAct::Unsilence(0), &mut out);
    assert_eq!(firing(&m).len(), 2);
    assert!(!has_id(&page_of(&m), "workspace-alerts-silences"));
}

#[test]
fn a_rule_that_is_turned_off_has_no_line_and_comes_back_when_it_is_turned_on() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let mut out = Vec::new();
    ws_monitor::reduce(&mut m.ws, MonitorAct::RuleOn("disk-85".to_string(), false), &mut out);
    assert!(!firing(&m).iter().any(|id| id.starts_with("alert:disk-85")), "{:?}", firing(&m));
    assert!(m.ws.workspace.monitor.off.contains(&"disk-85".to_string()));
    ws_monitor::reduce(&mut m.ws, MonitorAct::RuleOn("disk-85".to_string(), true), &mut out);
    assert!(firing(&m).iter().any(|id| id.starts_with("alert:disk-85")), "{:?}", firing(&m));
    assert!(m.ws.workspace.monitor.off.is_empty());
}

#[test]
fn the_firing_alerts_are_lines_of_the_one_list_on_the_overview() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-alerts");
    let lines = m.ws.lines();
    assert!(crate::ws_lines::to_look_at(&lines) >= 2);
    assert!(lines.iter().any(|l| l.id.starts_with("alert:disk-85") && l.level == Level::Warn));
}
