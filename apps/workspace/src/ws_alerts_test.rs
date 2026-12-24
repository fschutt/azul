//! The two panes of the alerts: what is wrong now and the way through it, and the rules.

use azworkspace_core::metrics::alerts::Active;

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

fn texts(dom: &Dom) -> Vec<String> {
    fn walk(dom: &Dom, out: &mut Vec<String>) {
        out.extend(dom.root.node_type.get_text().into_option().map(|text| text.as_str().to_string()));
        dom.children.as_slice().iter().for_each(|child| walk(child, out));
    }
    let mut out = Vec::new();
    walk(dom, &mut out);
    out
}

fn says(dom: &Dom, words: &str) -> bool {
    texts(dom).iter().any(|text| text.contains(words))
}

/// What fires now, by the id of its line.
fn firing(m: &Manager) -> Vec<String> {
    m.ws.lines().into_iter().map(|l| l.id).filter(|id| id.starts_with("alert:")).collect()
}

/// The active alert of `rule`, with its key.
fn active_of(m: &Manager, rule: &str) -> Active {
    m.ws.monitor.engine.alerts.active.iter().find(|a| a.rule == rule).cloned().expect("the alert of the scene")
}

/// The row of `rule` about the first server.
fn row(m: &Manager, rule: &str) -> String {
    slug(&format!("workspace-alert-{rule}-{}", m.ws.workspace.servers[0].id))
}

fn press(m: &mut Manager, what: MonitorAct) -> Vec<crate::ws_actions::Effect> {
    let mut out = Vec::new();
    ws_monitor::reduce(&mut m.ws, what, &mut out);
    out
}

/// Silences the line about `rule`, as the picker of its row does.
fn hush_line(m: &mut Manager, rule: &str, how_long: HowLong) -> Covers {
    let fault = faults(&m.ws, &m.ws.lines()).into_iter().find(|fault| fault.id.starts_with(rule)).expect("the line of the rule");
    let covers = fault.covers.clone();
    let out = press(m, MonitorAct::Silence { about: Box::new(fault.about), covers: fault.covers, how_long });
    assert!(out.iter().any(|e| matches!(e, crate::ws_actions::Effect::Save)));
    covers
}

fn rules_open(m: &mut Manager) -> Dom {
    press(m, MonitorAct::Alerts(Pane::Rules));
    page_of(m)
}

#[test]
fn the_page_opens_with_what_is_wrong_and_shows_no_rule() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-alerts");
    let dom = page_of(&m);
    for id in ["workspace-page-alerts", "workspace-alerts-pane", "workspace-alerts-active", "workspace-alerts-history"] {
        assert!(has_id(&dom, id), "{id}");
    }
    for rule in ["disk-85", "cert-14"] {
        let id = row(&m, rule);
        assert!(has_id(&dom, &id), "{id}");
        assert!(has_id(&dom, &format!("{id}-silence")), "{id}");
        assert!(has_id(&dom, &format!("{id}-place")), "{id} says where");
    }
    assert!(!has_id(&dom, "workspace-rules-servers") && !has_id(&dom, "workspace-rule-disk-85"));
    assert!(says(&dom, "Active (2)"), "{:?}", texts(&dom));
    assert!(says(&dom, "The disk / on Mail server is 88 % full."), "{:?}", texts(&dom));
    // the history is folded
    assert!(!says(&dom, "Started"));
}

#[test]
fn a_workspace_in_which_nothing_is_wrong_says_so_and_nothing_else() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-no-alerts");
    assert!(firing(&m).is_empty());
    let dom = page_of(&m);
    assert!(has_id(&dom, "workspace-alerts-none") && says(&dom, "No alerts"));
    for id in ["workspace-alerts-active", "workspace-alerts-quiet", "workspace-alerts-history"] {
        assert!(!has_id(&dom, id), "{id}");
    }
}

#[test]
fn a_server_that_does_not_answer_is_one_line_with_everything_that_hangs_on_it() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-server-down");
    let lines = firing(&m);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("alert:server-down"));
    let id = row(&m, "server-down");
    let dom = page_of(&m);
    assert!(says(&dom, "Mail server does not answer.") && says(&dom, "more alerts because of this"), "{:?}", texts(&dom));
    assert!(!says(&dom, "The disk"), "folded");
    press(&mut m, MonitorAct::Fold(Part::More(id.trim_start_matches("workspace-alert-").to_string())));
    let open = page_of(&m);
    assert!(says(&open, "The disk / on Mail server is 88 % full."), "{:?}", texts(&open));
}

/// The story of the task: it fires, is silenced for an hour, comes back, is mended, and is in the history.
#[test]
fn an_alert_is_silenced_for_an_hour_comes_back_is_mended_and_is_in_the_history() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let id = row(&m, "disk-85");
    let key = active_of(&m, "disk-85").key;
    hush_line(&mut m, "disk-85", HowLong::Hour);
    let quiet = page_of(&m);
    assert!(!has_id(&quiet, &id) && says(&quiet, "Active (1)") && says(&quiet, "Silenced (1)"), "{:?}", texts(&quiet));
    press(&mut m, MonitorAct::Fold(Part::Quiet));
    assert!(says(&page_of(&m), "until "), "a silence says its end");

    ws_monitor_scenes::apply(&mut m.ws, "monitor-hour-later");
    let back = page_of(&m);
    assert!(has_id(&back, &id) && says(&back, "Active (2)") && !has_id(&back, "workspace-alerts-quiet"), "{:?}", texts(&back));

    ws_monitor_scenes::apply(&mut m.ws, "monitor-disk-mended");
    assert!(!has_id(&page_of(&m), &id));
    press(&mut m, MonitorAct::Fold(Part::History));
    let story: Vec<What> = m.ws.monitor.engine.alerts.log.iter().filter(|c| matches!(&c.about, About::Alert(one) if one.rule == "disk-85" && one.key == key)).map(|c| c.what).collect();
    assert!(matches!(story.as_slice(), [What::Fired, What::Silenced(_), What::Returned, What::Resolved]), "{story:?}");
    let told = page_of(&m);
    for words in ["Started", "Silenced until ", "Silence ended", "Fixed"] {
        assert!(says(&told, words), "{words}: {:?}", texts(&told));
    }
}

#[test]
fn a_silence_can_be_ended_before_its_time() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let covers = hush_line(&mut m, "cert-14", HowLong::Mended);
    assert_eq!(firing(&m).len(), 1);
    press(&mut m, MonitorAct::Fold(Part::Quiet));
    assert!(says(&page_of(&m), "until fixed"));
    press(&mut m, MonitorAct::Unsilence(covers));
    assert_eq!(firing(&m).len(), 2);
    assert!(!has_id(&page_of(&m), "workspace-alerts-quiet"));
}

/// The bell counts the one list, and this pane shows it: what a look found and no rule watches is here too, and can be silenced.
#[test]
fn what_a_look_found_and_no_rule_watches_is_on_the_pane_and_what_is_only_not_done_is_not() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-empty");
    let line = |id: &str, level: Level| Line { id: id.to_string(), level, source: "Mail server".to_string(), words: azworkspace_core::words::Words::new("azworkspace-alerts-none"), fix: None, place: Place::Server("srv-1".to_string()) };
    let lines = vec![line("server:srv-1:ptr", Level::Fail), line("server:srv-1:not-looked", Level::Warn), line("server:srv-1:install", Level::Warn), line("server:srv-1:fine", Level::Ok)];
    let found = faults(&m.ws, &lines);
    assert_eq!(found.iter().map(|fault| fault.id.as_str()).collect::<Vec<_>>(), ["server-srv-1-ptr"]);
    assert_eq!(found[0].severity, Severity::Critical);
    let (about, covers) = (found[0].about.clone(), found[0].covers.clone());
    press(&mut m, MonitorAct::Silence { about: Box::new(about), covers, how_long: HowLong::Day });
    assert!(ws_monitor::with_alerts(&m.ws, lines).iter().all(|line| line.id != "server:srv-1:ptr"));
}

#[test]
fn the_rules_are_a_table_of_what_the_workspace_has_and_each_has_its_switch() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let dom = rules_open(&mut m);
    assert!(has_id(&dom, "workspace-rules-servers") && has_id(&dom, "workspace-rules-mail") && has_id(&dom, "workspace-rules-domains"));
    assert!(!has_id(&dom, "workspace-alerts-active"), "the rules are no alerts");
    for id in ["disk-85", "cert-14", "drift", "reboot-needed"] {
        assert!(has_id(&dom, &format!("workspace-rule-{id}")), "{id}");
    }
    assert!(says(&dom, "Disk over 85 %") && says(&dom, "10 minutes") && says(&dom, "Warning"), "{:?}", texts(&dom));

    m.ws.workspace.servers.clear();
    m.ws.workspace.domains.clear();
    m.ws.workspace.pages.list.clear();
    let bare = page_of(&m);
    assert!(has_id(&bare, "workspace-rules-none") && !has_id(&bare, "workspace-rules-servers"), "without a server there is no rule about servers");
}

#[test]
fn a_rule_that_is_turned_off_has_no_line_and_comes_back_when_it_is_turned_on() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    press(&mut m, MonitorAct::RuleOn("disk-85".to_string(), false));
    assert!(!firing(&m).iter().any(|id| id.starts_with("alert:disk-85")), "{:?}", firing(&m));
    assert!(m.ws.workspace.monitor.off.contains(&"disk-85".to_string()));
    press(&mut m, MonitorAct::RuleOn("disk-85".to_string(), true));
    assert!(m.ws.monitor.engine.alerts.active.iter().any(|a| a.rule == "disk-85"));
    assert!(m.ws.workspace.monitor.off.is_empty());
}

#[test]
fn the_firing_alerts_are_lines_of_the_one_list_that_the_bell_counts() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-alerts");
    let lines = m.ws.lines();
    assert!(crate::ws_lines::to_look_at(&lines) >= 2);
    assert!(lines.iter().any(|l| l.id.starts_with("alert:disk-85") && l.level == Level::Warn));
}
